//! Wi-Fi, local HTTP API and provisioning.
//!
//! The station is a *server*, not a client of somebody's cloud: every reading
//! and alert is available at `http://<station>/api/v1/...` on the local
//! network. When the network is gone it keeps measuring into flash; the history
//! endpoint marks backlog with `"stale": true` instead of pretending it is new.
//!
//! Provisioning is deliberately local too: with no credentials the station
//! raises an open access point and serves a setup form at 192.168.4.1.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;
use core::fmt::Write as _;
use core::net::{Ipv4Addr, SocketAddr, SocketAddrV4};

use barnowl_core::alerts::{ALERT_INFOS, Alerts};
use barnowl_core::battery::PowerMode;
use barnowl_core::config::Config;
use barnowl_core::fmt as bfmt;
use barnowl_core::sample::Sample;
use barnowl_core::trend::Trend;
use critical_section::Mutex;
use edge_dhcp::{
    io::{self, DEFAULT_SERVER_PORT},
    server::{Server, ServerOptions},
};
use edge_nal::UdpBind;
use edge_nal_embassy::{Udp, UdpBuffers};
use embassy_net::{
    Config as NetConfig, IpAddress, IpListenEndpoint, Ipv4Cidr, Runner, Stack, StackResources,
    StaticConfigV4,
    dns::DnsQueryType,
    tcp::TcpSocket,
    udp::{PacketMetadata, UdpSocket},
};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use embedded_io_async::Write;
use esp_hal::rtc_cntl::Rtc;
use esp_println::println;
use esp_wifi::wifi::{
    AccessPointConfiguration, AuthMethod, ClientConfiguration, Configuration, WifiApDevice,
    WifiController, WifiDevice, WifiEvent, WifiStaDevice,
};
use heapless::String as HString;
use static_cell::StaticCell;

use crate::display::NetState;
use crate::timebase;

pub const HTTP_PORT: u16 = 80;
pub const AP_IP: Ipv4Addr = Ipv4Addr::new(192, 168, 4, 1);

#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub history: Vec<Sample>,
    pub latest: Option<Sample>,
    pub alerts: Alerts,
    pub temp_trend: Trend,
    pub rh_trend: Trend,
    pub pressure_trend: Trend,
    pub battery_pct: Option<u8>,
    pub battery_days: Option<f32>,
    pub usb_powered: bool,
    pub mode: PowerMode,
    pub net: NetState,
    pub ip: Option<Ipv4Addr>,
    pub awake_ms: u32,
    /// Moving average of the wake length that feeds the autonomy estimate.
    pub awake_ms_avg: u32,
    /// Boots since the statistics were created (one per wake on battery).
    pub wakes: u32,
    /// Seconds spent awake across those wakes (counted on battery only).
    pub total_awake_s: u32,
    pub interval_s: u32,
    pub now: u32,
    pub time_synced: bool,
}

static APP: Mutex<RefCell<Option<AppState>>> = Mutex::new(RefCell::new(None));

pub fn publish_state(state: AppState) {
    critical_section::with(|cs| {
        *APP.borrow(cs).borrow_mut() = Some(state);
    });
}

fn with_state<R>(f: impl FnOnce(&AppState) -> R) -> Option<R> {
    critical_section::with(|cs| {
        let cell = APP.borrow(cs);
        let state = cell.borrow();
        state.as_ref().map(f)
    })
}

/// A configuration change requested over HTTP. The main task owns the flash
/// and applies it; the HTTP task never writes flash while the radio is on.
#[derive(Clone, Copy)]
pub struct SetupUpdate {
    pub config: Config,
    pub epoch: Option<u32>,
}

pub static SETUP: Channel<CriticalSectionRawMutex, SetupUpdate, 2> = Channel::new();

pub fn poll_setup() -> Option<SetupUpdate> {
    SETUP.try_receive().ok()
}

// ---- Wi-Fi tasks ---------------------------------------------------------

#[embassy_executor::task]
pub async fn connection_sta(
    mut controller: WifiController<'static>,
    ssid: HString<32>,
    password: HString<64>,
) {
    loop {
        if !matches!(controller.is_started(), Ok(true)) {
            let client = Configuration::Client(ClientConfiguration {
                ssid: ssid.clone(),
                password: password.clone(),
                auth_method: if password.is_empty() {
                    AuthMethod::None
                } else {
                    AuthMethod::WPA2Personal
                },
                ..Default::default()
            });
            if controller.set_configuration(&client).is_err() {
                Timer::after(Duration::from_secs(5)).await;
                continue;
            }
            if controller.start_async().await.is_err() {
                Timer::after(Duration::from_secs(5)).await;
                continue;
            }
        }
        if controller.connect_async().await.is_ok() {
            controller.wait_for_event(WifiEvent::StaDisconnected).await;
        }
        Timer::after(Duration::from_secs(5)).await;
    }
}

#[embassy_executor::task]
pub async fn connection_ap(mut controller: WifiController<'static>, ssid: HString<32>) {
    loop {
        if !matches!(controller.is_started(), Ok(true)) {
            let access_point = Configuration::AccessPoint(AccessPointConfiguration {
                ssid: ssid.clone(),
                max_connections: 2,
                ..Default::default()
            });
            if controller.set_configuration(&access_point).is_err() {
                Timer::after(Duration::from_secs(2)).await;
                continue;
            }
            if controller.start_async().await.is_err() {
                Timer::after(Duration::from_secs(2)).await;
                continue;
            }
        }
        controller.wait_for_event(WifiEvent::ApStop).await;
        Timer::after(Duration::from_secs(2)).await;
    }
}

#[embassy_executor::task]
pub async fn net_task_sta(mut runner: Runner<'static, WifiDevice<'static, WifiStaDevice>>) {
    runner.run().await
}

#[embassy_executor::task]
pub async fn net_task_ap(mut runner: Runner<'static, WifiDevice<'static, WifiApDevice>>) {
    runner.run().await
}

#[embassy_executor::task]
pub async fn dhcp_task(stack: Stack<'static>) {
    static BUFFERS: StaticCell<UdpBuffers<3, 1024, 1024, 10>> = StaticCell::new();
    let ip = AP_IP;
    let mut buf = [0u8; 1500];
    let mut gw_buf = [Ipv4Addr::UNSPECIFIED];
    let buffers = BUFFERS.init(UdpBuffers::new());
    let unbound = Udp::new(stack, buffers);
    let mut bound = match unbound
        .bind(SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::UNSPECIFIED,
            DEFAULT_SERVER_PORT,
        )))
        .await
    {
        Ok(bound) => bound,
        Err(_) => return,
    };

    loop {
        let _ = io::server::run(
            &mut Server::<_, 64>::new_with_et(ip),
            &ServerOptions::new(ip, Some(&mut gw_buf)),
            &mut bound,
            &mut buf,
        )
        .await;
        Timer::after(Duration::from_millis(500)).await;
    }
}

// ---- SNTP ----------------------------------------------------------------

/// Ask a public NTP server for the time. Returns true when the RTC was set.
/// The station works without this; it only means timestamps are "restored" and
/// flagged as not synced.
pub async fn sync_time(stack: Stack<'static>, rtc: &Rtc<'_>) -> bool {
    let addresses = match with_timeout(
        Duration::from_secs(6),
        stack.dns_query("pool.ntp.org", DnsQueryType::A),
    )
    .await
    {
        Ok(Ok(addresses)) if !addresses.is_empty() => addresses,
        _ => return false,
    };
    let Some(IpAddress::Ipv4(server)) = addresses.first().copied() else {
        return false;
    };

    let mut rx_meta = [PacketMetadata::EMPTY; 2];
    let mut rx_buffer = [0u8; 128];
    let mut tx_meta = [PacketMetadata::EMPTY; 2];
    let mut tx_buffer = [0u8; 128];
    let mut socket = UdpSocket::new(
        stack,
        &mut rx_meta,
        &mut rx_buffer,
        &mut tx_meta,
        &mut tx_buffer,
    );
    if socket.bind(0).is_err() {
        return false;
    }

    let mut request = [0u8; 48];
    request[0] = 0x1B; // LI=0, version 3, client mode
    if socket
        .send_to(&request, SocketAddrV4::new(server, 123))
        .await
        .is_err()
    {
        return false;
    }

    let mut response = [0u8; 48];
    let length = match with_timeout(Duration::from_secs(4), socket.recv_from(&mut response)).await {
        Ok(Ok((length, _))) => length,
        _ => return false,
    };
    if length < 48 {
        return false;
    }
    let seconds = u32::from_be_bytes([response[40], response[41], response[42], response[43]]);
    // NTP epoch is 1900-01-01; Unix epoch is 1970-01-01.
    if seconds < 2_208_988_800 {
        return false;
    }
    let epoch = seconds - 2_208_988_800;
    timebase::set(rtc, epoch);
    true
}

// ---- HTTP ----------------------------------------------------------------

static RX_BUFFER: StaticCell<[u8; 4096]> = StaticCell::new();
static TX_BUFFER: StaticCell<[u8; 4096]> = StaticCell::new();

const INDEX_HTML: &str = r#"<!doctype html><html lang="es"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="refresh" content="30">
<title>barnowl</title><style>
:root{color-scheme:dark}body{font-family:system-ui,sans-serif;margin:0;background:#101418;color:#e8eef2}
main{max-width:44rem;margin:0 auto;padding:1.2rem}h1{font-size:1.1rem;letter-spacing:.18em;color:#8fb7a8}
.grid{display:grid;grid-template-columns:repeat(3,1fr);gap:.7rem}.card{background:#182026;border-radius:.7rem;padding:.8rem}
.v{font-size:1.7rem;font-variant-numeric:tabular-nums}.u{font-size:.75rem;color:#8b9aa4}.alert{background:#7a2a22;padding:.7rem;border-radius:.6rem;margin:1rem 0}
.ok{color:#8fb7a8}.small{font-size:.8rem;color:#8b9aa4}form{display:grid;gap:.5rem;margin-top:1rem}input,button{background:#182026;color:#e8eef2;border:1px solid #2a3944;border-radius:.4rem;padding:.5rem}
</style></head><body><main><h1>BARNOWL</h1>"#;

const INDEX_FOOTER: &str = r#"<p class="small"><a href="/setup">Configurar red WiFi</a></p><p class="small">Esta estacion no usa nube: mide, decide y publica en la red local.</p></main></body></html>"#;

const SETUP_HTML: &str = r#"<!doctype html><html lang="es"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>barnowl setup</title><style>
:root{color-scheme:dark}body{font-family:system-ui,sans-serif;background:#101418;color:#e8eef2;margin:0}
main{max-width:28rem;margin:0 auto;padding:1.5rem}h1{font-size:1.2rem;letter-spacing:.15em;color:#8fb7a8}
form{display:grid;gap:.6rem;margin-top:1rem}label{font-size:.85rem;color:#8b9aa4}input,button{background:#182026;color:#e8eef2;border:1px solid #2a3944;border-radius:.4rem;padding:.6rem}
</style></head><body><main><h1>BARNOWL</h1><p class="small">Configura la red de la casa. La estacion se reinicia al guardar.</p>
<form method="post" action="/setup">
<label>Red WiFi (SSID) <input name="ssid" maxlength="32" required></label>
<label>Contrasena <input name="pass" type="password" maxlength="64"></label>
<label>Zona horaria (minutos, Bolivia = -240) <input name="tz" type="number" value="-240"></label>
<input type="hidden" name="epoch" id="epoch">
<button>Guardar y reiniciar</button></form>
<p class="small">El reloj se pone con la hora de este navegador.</p>
<script>document.getElementById('epoch').value=Math.floor(Date.now()/1000)</script>
</main></body></html>"#;

pub async fn serve(stack: Stack<'static>, deadline: Option<Instant>) {
    let rx = RX_BUFFER.init([0u8; 4096]);
    let tx = TX_BUFFER.init([0u8; 4096]);

    // TCP accept is only valid once the interface has an address. The DHCP
    // server can bind earlier; the HTTP server must not.
    while !stack.is_config_up() {
        Timer::after(Duration::from_millis(100)).await;
    }
    println!("http: listening on port {HTTP_PORT}");

    loop {
        if let Some(deadline) = deadline {
            if Instant::now() >= deadline {
                break;
            }
        }

        let mut socket = TcpSocket::new(stack, &mut rx[..], &mut tx[..]);
        socket.set_timeout(Some(Duration::from_secs(3)));

        let accepted = with_timeout(
            Duration::from_millis(800),
            socket.accept(IpListenEndpoint {
                addr: None,
                port: HTTP_PORT,
            }),
        )
        .await;
        if !matches!(accepted, Ok(Ok(()))) {
            socket.abort();
            continue;
        }

        let mut request = [0u8; 2048];
        let length = match with_timeout(
            Duration::from_secs(2),
            read_request(&mut socket, &mut request),
        )
        .await
        {
            Ok(Ok(length)) => length,
            _ => {
                socket.abort();
                continue;
            }
        };

        let response = route(&request[..length]);
        let mut header = String::new();
        let _ = write!(
            header,
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
            response.status,
            status_text(response.status),
            response.content_type,
            response.body.len()
        );
        let _ = socket.write_all(header.as_bytes()).await;
        let _ = socket.write_all(response.body.as_bytes()).await;
        let _ = socket.flush().await;
        socket.close();
    }
}

async fn read_request(socket: &mut TcpSocket<'_>, buffer: &mut [u8]) -> Result<usize, ()> {
    let mut length = 0;
    loop {
        if length == buffer.len() {
            return Ok(length);
        }
        let read = socket.read(&mut buffer[length..]).await.map_err(|_| ())?;
        if read == 0 {
            return Ok(length);
        }
        length += read;
        if buffer[..length]
            .windows(4)
            .any(|window| window == b"\r\n\r\n")
        {
            return Ok(length);
        }
    }
}

struct Response {
    status: u16,
    content_type: &'static str,
    body: String,
}

fn status_text(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        503 => "Service Unavailable",
        _ => "OK",
    }
}

fn route(request: &[u8]) -> Response {
    let text = match core::str::from_utf8(request) {
        Ok(text) => text,
        Err(_) => return text_response(400, "text/plain", "bad request"),
    };
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let target = parts.next().unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let body = text.split("\r\n\r\n").nth(1).unwrap_or("");

    let Some(response) = with_state(|state| dispatch(state, method, path, query, body)) else {
        return text_response(503, "text/plain", "starting");
    };
    response
}

fn dispatch(state: &AppState, method: &str, path: &str, query: &str, body: &str) -> Response {
    match (method, path) {
        ("GET", "/") => {
            if state.config.has_wifi() {
                html_response(dashboard(state))
            } else {
                html_response(setup_page(state))
            }
        }
        ("GET", "/setup") => html_response(setup_page(state)),
        ("POST", "/setup") => setup_post(state, body),
        ("GET", "/api/v1/now") => json_response(now_json(state)),
        ("GET", "/api/v1/history") => json_response(history_json(state, query)),
        ("GET", "/api/v1/config") => json_response(config_json(&state.config)),
        ("POST", "/api/v1/config") => config_post(state, body),
        ("GET", "/healthz") => text_response(200, "text/plain", "ok"),
        ("GET", "/favicon.ico") => text_response(204, "text/plain", ""),
        _ => text_response(404, "text/plain", "not found"),
    }
}

fn html_response(body: String) -> Response {
    Response {
        status: 200,
        content_type: "text/html; charset=utf-8",
        body,
    }
}

fn json_response(body: String) -> Response {
    Response {
        status: 200,
        content_type: "application/json",
        body,
    }
}

fn text_response(status: u16, content_type: &'static str, body: &str) -> Response {
    Response {
        status,
        content_type,
        body: body.to_string(),
    }
}

fn dashboard(state: &AppState) -> String {
    let mut out = String::with_capacity(4096);
    out.push_str(INDEX_HTML);
    match state.alerts.primary() {
        Some(alert) => {
            let _ = write!(
                out,
                "<div class=\"alert\"><strong>!</strong> {}</div>",
                alert.message
            );
        }
        None => out.push_str("<div class=\"card ok\">todo en orden</div>"),
    }
    let _ = write!(
        out,
        "<div class=\"grid\"><div class=\"card\"><div class=\"u\">TEMPERATURA</div><div class=\"v\">"
    );
    match state.latest {
        Some(sample) if sample.sensor_ok() => {
            let _ = bfmt::fmt_temp(&mut out, sample.temp_c());
            out.push_str(" &deg;C</div><div class=\"u\">");
            out.push_str(state.temp_trend.label_es());
            out.push_str("</div></div>");
            out.push_str("<div class=\"card\"><div class=\"u\">HUMEDAD</div><div class=\"v\">");
            let _ = bfmt::fmt_percent(&mut out, sample.rh_pct());
            out.push_str(" %</div><div class=\"u\">");
            out.push_str(state.rh_trend.label_es());
            out.push_str("</div></div>");
            out.push_str("<div class=\"card\"><div class=\"u\">PRESION</div><div class=\"v\">");
            let _ = bfmt::fmt_pressure(&mut out, sample.press_hpa());
            out.push_str(" <span class=\"u\">hPa</span></div><div class=\"u\">");
            out.push_str(state.pressure_trend.label_es());
            out.push_str("</div></div></div>");
        }
        _ => {
            out.push_str("--.- &deg;C</div></div><div class=\"card\"><div class=\"u\">HUMEDAD</div><div class=\"v\">-- %</div></div><div class=\"card\"><div class=\"u\">PRESION</div><div class=\"v\">---- hPa</div></div></div>");
        }
    }

    out.push_str("<div class=\"card\" style=\"margin-top:.8rem\"><div class=\"u\">BATERIA</div><div class=\"v\">");
    match (state.battery_pct, state.battery_days) {
        (Some(pct), Some(days)) => {
            let _ = write!(out, "{pct}%");
            out.push_str(" <span class=\"u\">");
            let _ = bfmt::fmt_days(&mut out, days);
            out.push_str(" dias</span>");
        }
        _ if state.usb_powered => out.push_str("USB"),
        _ => out.push_str("sin bateria"),
    }
    let _ = write!(
        out,
        "</div><div class=\"u\">modo {} - cada {} s - {} - despierta {} ms</div></div>",
        state.mode.label_es(),
        state.interval_s,
        if state.time_synced {
            "hora sincronizada"
        } else {
            "hora restaurada"
        },
        state.awake_ms
    );

    if !state.history.is_empty() {
        out.push_str("<div class=\"card\" style=\"margin-top:.8rem\"><div class=\"u\">PRESION, ULTIMAS HORAS</div>");
        push_sparkline(&mut out, &state.history);
        out.push_str("</div>");
    }

    let _ = write!(
        out,
        r#"<form method="post" action="/api/v1/config">
<label class="small">Intervalo (s) <input name="interval" type="number" min="10" max="3600" value="{}"></label>
<label class="small">Cada cuantas medidas publica <input name="publish" type="number" min="1" max="12" value="{}"></label>
<label class="small">Zona horaria (min) <input name="tz" type="number" min="-720" max="840" value="{}"></label>
<button>Guardar</button></form>"#,
        state.config.interval_s, state.config.publish_every, state.config.tz_offset_min
    );
    out.push_str(INDEX_FOOTER);
    out
}

fn push_sparkline(out: &mut String, history: &[Sample]) {
    let mut points = String::new();
    let samples: Vec<Sample> = history
        .iter()
        .copied()
        .filter(|sample| sample.ts != 0 && sample.sensor_ok())
        .collect();
    if samples.len() < 2 {
        return;
    }
    let start = samples.len().saturating_sub(96);
    let samples = &samples[start..];
    let mut min = f32::MAX;
    let mut max = f32::MIN;
    for sample in samples {
        min = min.min(sample.press_hpa());
        max = max.max(sample.press_hpa());
    }
    if max - min < 0.5 {
        min -= 0.25;
        max += 0.25;
    }
    let span = (max - min).max(0.1);
    for (index, sample) in samples.iter().enumerate() {
        let x = 4.0 + index as f32 * 292.0 / (samples.len() as f32 - 1.0);
        let y = 54.0 - (sample.press_hpa() - min) / span * 48.0;
        let _ = write!(points, "{x:.1},{y:.1} ");
    }
    let _ = write!(
        out,
        "<svg viewBox=\"0 0 300 60\" width=\"100%\" height=\"60\" preserveAspectRatio=\"none\"><polyline fill=\"none\" stroke=\"#8fb7a8\" stroke-width=\"1.5\" points=\"{}\"/></svg>",
        points
    );
}

fn setup_page(_state: &AppState) -> String {
    SETUP_HTML.to_string()
}

fn setup_post(state: &AppState, body: &str) -> Response {
    let fields = parse_form(body);
    let ssid = field(&fields, "ssid").cloned().unwrap_or_default();
    let password = field(&fields, "pass").cloned().unwrap_or_default();
    if ssid.is_empty() {
        return text_response(400, "text/plain", "ssid required");
    }
    let mut config = state.config;
    if !config.set_ssid(&ssid) || !config.set_password(&password) {
        return text_response(400, "text/plain", "too long");
    }
    if let Some(tz) = field(&fields, "tz").and_then(|value| value.parse::<i16>().ok()) {
        config.tz_offset_min = tz;
    }
    config.sanitize();
    let epoch = field(&fields, "epoch")
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|epoch| *epoch > 1_700_000_000);
    if SETUP.try_send(SetupUpdate { config, epoch }).is_err() {
        return text_response(503, "text/plain", "busy");
    }
    html_response(
        "<!doctype html><meta charset=\"utf-8\"><body style=\"font-family:system-ui;background:#101418;color:#e8eef2;padding:2rem\"><h1>Guardado</h1><p>La estacion se reinicia y se conecta a la red.</p></body>".to_string(),
    )
}

fn config_post(state: &AppState, body: &str) -> Response {
    let fields = parse_form(body);
    let mut config = state.config;
    if let Some(value) = field(&fields, "interval").and_then(|value| value.parse::<u16>().ok()) {
        config.interval_s = value;
    }
    if let Some(value) = field(&fields, "publish").and_then(|value| value.parse::<u8>().ok()) {
        config.publish_every = value;
    }
    if let Some(value) = field(&fields, "tz").and_then(|value| value.parse::<i16>().ok()) {
        config.tz_offset_min = value;
    }
    if let Some(value) = field(&fields, "capacity").and_then(|value| value.parse::<u16>().ok()) {
        config.capacity_mah = value;
    }
    if let Some(value) = field(&fields, "sleep_ua").and_then(|value| value.parse::<u32>().ok()) {
        config.sleep_current_ua = value;
    }
    if let Some(value) = field(&fields, "awake_ma").and_then(|value| value.parse::<u8>().ok()) {
        config.awake_current_ma = value;
    }
    if let Some(value) = field(&fields, "power").and_then(|value| value.parse::<u8>().ok()) {
        config.power_override = value;
    }
    config.sanitize();
    if SETUP
        .try_send(SetupUpdate {
            config,
            epoch: None,
        })
        .is_err()
    {
        return text_response(503, "text/plain", "busy");
    }
    json_response("{\"saved\":true,\"restart\":true}".to_string())
}

fn now_json(state: &AppState) -> String {
    let mut out = String::with_capacity(1024);
    out.push_str("{\"station\":\"barnowl\",\"version\":\"");
    out.push_str(barnowl_core::VERSION);
    let _ = write!(
        out,
        "\",\"now\":{},\"time_synced\":{},\"sensor\":{{\"ok\":{},\"temp_c\":",
        state.now,
        state.time_synced,
        state
            .latest
            .map(|sample| sample.sensor_ok())
            .unwrap_or(false)
    );
    push_opt_f32(
        &mut out,
        state
            .latest
            .filter(|sample| sample.sensor_ok())
            .map(|s| s.temp_c()),
        2,
    );
    out.push_str(",\"rh_pct\":");
    push_opt_f32(
        &mut out,
        state
            .latest
            .filter(|sample| sample.sensor_ok())
            .map(|s| s.rh_pct()),
        2,
    );
    out.push_str(",\"pressure_hpa\":");
    push_opt_f32(
        &mut out,
        state
            .latest
            .filter(|sample| sample.sensor_ok())
            .map(|s| s.press_hpa()),
        2,
    );
    out.push_str(",\"error\":{\"temp_c\":0.3,\"rh_pct\":2.0,\"pressure_hpa\":1.0}}");

    out.push_str(",\"battery\":{\"present\":");
    let present = state.battery_pct.is_some();
    let _ = write!(out, "{present},\"mv\":");
    match state.latest.filter(|sample| sample.battery_present()) {
        Some(sample) => {
            let _ = write!(out, "{}", sample.battery_mv);
        }
        None => out.push_str("null"),
    }
    out.push_str(",\"percent\":");
    match state.battery_pct {
        Some(pct) => {
            let _ = write!(out, "{pct}");
        }
        None => out.push_str("null"),
    }
    out.push_str(",\"days_left\":");
    push_opt_f32(&mut out, state.battery_days, 2);
    let _ = write!(out, ",\"usb\":{}}}", state.usb_powered);

    let _ = write!(
        out,
        ",\"trends\":{{\"temp\":\"{}\",\"rh\":\"{}\",\"pressure\":\"{}\"}}",
        state.temp_trend.api(),
        state.rh_trend.api(),
        state.pressure_trend.api()
    );

    out.push_str(",\"alerts\":[");
    for (index, info) in ALERT_INFOS.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"id\":\"{}\",\"name\":\"{}\",\"active\":{},\"since\":{},\"condition\":\"{}\"}}",
            info.api,
            info.name,
            state.alerts.is_active(info.id),
            state.alerts.since(info.id),
            info.condition
        );
    }
    out.push(']');

    let _ = write!(
        out,
        ",\"power\":{{\"mode\":\"{}\",\"interval_s\":{},\"awake_ms\":{},\"awake_ms_avg\":{},\"wakes\":{},\"total_awake_s\":{},\"autonomy_days\":",
        state.mode.api(),
        state.interval_s,
        state.awake_ms,
        state.awake_ms_avg,
        state.wakes,
        state.total_awake_s
    );
    push_opt_f32(&mut out, state.battery_days, 2);
    out.push_str("},\"network\":{\"state\":\"");
    out.push_str(net_state_api(state.net));
    out.push_str("\",\"ip\":");
    match state.ip {
        Some(ip) => {
            let _ = write!(out, "\"{ip}\"");
        }
        None => out.push_str("null"),
    }
    out.push_str("}}");
    out
}

fn history_json(state: &AppState, query: &str) -> String {
    let hours = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("hours="))
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(6)
        .clamp(1, 24);
    let cutoff = state.now.saturating_sub(hours * 3600);
    let mut out = String::with_capacity(4096);
    let _ = write!(
        out,
        "{{\"station\":\"barnowl\",\"now\":{},\"hours\":{},\"samples\":[",
        state.now, hours
    );
    let mut first = true;
    for sample in state.history.iter() {
        if sample.ts == 0 || sample.ts < cutoff {
            continue;
        }
        if !first {
            out.push(',');
        }
        first = false;
        let stale = sample.is_stale(state.now, state.interval_s);
        let _ = write!(out, "{{\"ts\":{},\"iso\":\"", sample.ts);
        let _ = bfmt::fmt_iso8601(&mut out, sample.ts);
        out.push_str("\",\"temp_c\":");
        push_opt_f32(
            &mut out,
            Some(sample.temp_c()).filter(|_| sample.sensor_ok()),
            2,
        );
        out.push_str(",\"rh_pct\":");
        push_opt_f32(
            &mut out,
            Some(sample.rh_pct()).filter(|_| sample.sensor_ok()),
            2,
        );
        out.push_str(",\"pressure_hpa\":");
        push_opt_f32(
            &mut out,
            Some(sample.press_hpa()).filter(|_| sample.sensor_ok()),
            2,
        );
        let _ = write!(
            out,
            ",\"battery_mv\":{},\"alerts\":{},\"stale\":{}}}",
            sample.battery_mv,
            sample.alerts(),
            stale
        );
    }
    out.push_str("]}");
    out
}

fn config_json(config: &Config) -> String {
    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"interval_s\":{},\"publish_every\":{},\"tz_offset_min\":{},\"power_override\":{},\"capacity_mah\":{},\"sleep_current_ua\":{},\"awake_current_ma\":{},\"ssid\":\"{}\",\"thresholds\":{{\"rain_drop_hpa\":{:.1},\"mold_rh\":{},\"cold_c\":{:.1},\"low_battery_pct\":{}}}}}",
        config.interval_s,
        config.publish_every,
        config.tz_offset_min,
        config.power_override,
        config.capacity_mah,
        config.sleep_current_ua,
        config.awake_current_ma,
        config.ssid_str(),
        config.rain_drop_x10 as f32 / 10.0,
        config.mold_rh,
        config.cold_c_x10 as f32 / 10.0,
        config.low_batt_pct
    );
    out
}

fn push_opt_f32(out: &mut String, value: Option<f32>, decimals: u8) {
    match value {
        Some(value) => {
            let _ = bfmt::fmt_fixed(out, value, decimals);
        }
        None => out.push_str("null"),
    }
}

fn net_state_api(state: NetState) -> &'static str {
    match state {
        NetState::Off => "off",
        NetState::AccessPoint => "ap",
        NetState::Connecting => "connecting",
        NetState::Online => "online",
    }
}

fn parse_form(body: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    for pair in body.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        fields.push((url_decode(key), url_decode(value)));
    }
    fields
}

fn field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a String> {
    fields
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

fn url_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let high = hex(bytes[index + 1]);
                let low = hex(bytes[index + 2]);
                match (high, low) {
                    (Some(high), Some(low)) => {
                        out.push((high << 4 | low) as char);
                        index += 3;
                    }
                    _ => {
                        out.push('%');
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte as char);
                index += 1;
            }
        }
    }
    out
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[embassy_executor::task]
pub async fn http_task(stack: Stack<'static>) {
    serve(stack, None).await
}

pub fn stack_resources() -> &'static mut StackResources<4> {
    static RESOURCES: StaticCell<StackResources<4>> = StaticCell::new();
    RESOURCES.init(StackResources::new())
}

pub fn station_net_config() -> NetConfig {
    NetConfig::dhcpv4(Default::default())
}

pub fn access_point_net_config() -> NetConfig {
    NetConfig::ipv4_static(StaticConfigV4 {
        address: Ipv4Cidr::new(AP_IP, 24),
        gateway: Some(AP_IP),
        dns_servers: heapless::Vec::<Ipv4Addr, 3>::new(),
    })
}
