use crate::{Studio, chart::View};
use anyhow::{Result, anyhow, ensure};
use eframe::egui::{self, Color32};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    net::{Ipv4Addr, TcpListener, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tiny_http::{Header, Method, Request, Response, Server};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    grid: Option<GridInput>,
    repeat: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GridInput {
    start: String,
    stop: String,
    count: String,
    step_hz: Option<u32>,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum MarkerEdit {
    Visibility {
        visible: bool,
    },
    SetType {
        id: u32,
        search: Option<crate::markers::Search>,
    },
    Configure {
        count: usize,
        search: crate::markers::Search,
    },
    Enable {
        id: u32,
        enabled: bool,
    },
    SaveSet {
        name: String,
    },
    LoadSet {
        name: String,
    },
    DeleteSet {
        name: String,
    },
    Add {
        hz: u32,
    },
    Move {
        id: u32,
        hz: u32,
    },
    Remove {
        id: u32,
    },
    Clear,
    Minimum,
}
enum Action {
    SyncClock,
    Panel(crate::front_panel::Input),
    Image,
    Marker(MarkerEdit),
    Grid(GridInput),
    State,
    Trace,
    Start(Start),
    Stop,
}
struct Message {
    action: Action,
    deadline: Instant,
    reply: mpsc::Sender<(u16, Value)>,
}

struct Session {
    link: String,
    pin: String,
    code: qrcode::QrCode,
    inbox: mpsc::Receiver<Message>,
    enabled: Arc<AtomicBool>,
    server: Arc<Server>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.enabled.store(false, Ordering::Release);
        self.server.unblock();
    }
}

#[derive(Default)]
pub struct Remote {
    session: Option<Session>,
    error: String,
    revision: u64,
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).expect("static HTTP header")
}

fn respond(req: Request, status: u16, mime: &str, body: String) {
    let response=Response::from_string(body).with_status_code(status)
        .with_header(header("Content-Type",mime)).with_header(header("Cache-Control","no-store"))
        .with_header(header("Referrer-Policy","no-referrer"))
        .with_header(header("X-Content-Type-Options","nosniff"))
        .with_header(header("Content-Security-Policy","default-src 'none'; script-src 'self'; style-src 'self'; img-src data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"));
    let _ = req.respond(response);
}

fn handle(req: Request, auth: &str, queue: &mpsc::SyncSender<Message>, ctx: &egui::Context) {
    if *req.method() == Method::Get {
        let asset = match req.url() {
            "/" => Some(("text/html; charset=utf-8", include_str!("web/index.html"))),
            "/studio.css" => Some(("text/css", include_str!("web/studio.css"))),
            "/studio.js" => Some(("text/javascript", include_str!("web/studio.js"))),
            _ => None,
        };
        if let Some((mime, body)) = asset {
            respond(req, 200, mime, body.into());
            return;
        }
    }
    let mime = "application/json";
    if !req
        .headers()
        .iter()
        .any(|h| h.field.equiv("Authorization") && h.value.as_str() == auth)
    {
        respond(
            req,
            401,
            mime,
            json!({"error":"Open the current pairing link from Studio."}).to_string(),
        );
        return;
    }
    let action = match (req.method(), req.url()) {
        (&Method::Get, "/api/lcd") => Action::Image,
        (&Method::Post, "/api/panel") => {
            let input = req
                .headers()
                .iter()
                .find(|h| h.field.equiv("X-Sweep-Settings"))
                .filter(|h| h.value.len() <= 512)
                .and_then(|h| serde_json::from_str(h.value.as_str()).ok());
            let Some(input) = input else {
                respond(
                    req,
                    400,
                    mime,
                    json!({"error":"Invalid panel input"}).to_string(),
                );
                return;
            };
            Action::Panel(input)
        }
        (&Method::Get, "/api/state") => Action::State,
        (&Method::Get, "/api/trace") => Action::Trace,
        (&Method::Post, "/api/clock/sync") => Action::SyncClock,
        (&Method::Post, "/api/stop") => Action::Stop,
        (&Method::Post, path @ ("/api/marker" | "/api/grid")) => {
            let payload = req
                .headers()
                .iter()
                .find(|h| h.field.equiv("X-Sweep-Settings"))
                .map(|h| h.value.as_str())
                .filter(|s| s.len() <= 512);
            let action = payload.and_then(|s| {
                if path == "/api/marker" {
                    serde_json::from_str(s).ok().map(Action::Marker)
                } else {
                    serde_json::from_str(s).ok().map(Action::Grid)
                }
            });
            let Some(action) = action else {
                respond(
                    req,
                    400,
                    mime,
                    json!({"error":"Invalid settings"}).to_string(),
                );
                return;
            };
            action
        }
        (&Method::Post, "/api/start") => {
            let options = req
                .headers()
                .iter()
                .find(|h| h.field.equiv("X-Sweep-Settings"))
                .map(|h| h.value.as_str())
                .filter(|v| v.len() <= 512)
                .and_then(|v| serde_json::from_str(v).ok());
            let Some(options) = options else {
                respond(
                    req,
                    400,
                    mime,
                    json!({"error":"Invalid sweep settings"}).to_string(),
                );
                return;
            };
            Action::Start(options)
        }
        _ => {
            respond(req, 404, mime, "{}".into());
            return;
        }
    };
    let (reply, rx) = mpsc::channel();
    let wait = Duration::from_secs(4);
    if queue
        .try_send(Message {
            action,
            deadline: Instant::now() + wait,
            reply,
        })
        .is_err()
    {
        respond(
            req,
            503,
            mime,
            json!({"error":"Studio is busy"}).to_string(),
        );
        return;
    }
    ctx.request_repaint();
    let (status, body) = rx
        .recv_timeout(wait)
        .unwrap_or_else(|_| (503, json!({"error":"Desktop unavailable"})));
    respond(req, status, mime, body.to_string());
}

impl Session {
    fn open(ctx: egui::Context) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        let port = listener.local_addr()?.port();
        // UDP connect selects the LAN route without sending any packets.
        let probe = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        let addr = probe
            .connect("192.0.2.1:9")
            .and_then(|()| probe.local_addr())
            .map(|a| a.ip())
            .unwrap_or(Ipv4Addr::LOCALHOST.into());
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| anyhow!("Cannot generate pairing key: {e}"))?;
        let token: String = bytes.iter().map(|v| format!("{v:02x}")).collect();
        let link = format!("http://{addr}:{port}/#{token}");
        let code = qrcode::QrCode::new(&link).map_err(|e| anyhow!("Pairing code error: {e:?}"))?;
        let pin = format!(
            "{:08}",
            getrandom::u32().map_err(|e| anyhow!("Cannot generate pairing code: {e}"))?
                % 100_000_000
        );
        let expected_pin = pin.clone();
        let server = Arc::new(Server::from_listener(listener, None).map_err(|e| anyhow!("{e}"))?);
        let enabled = Arc::new(AtomicBool::new(true));
        let (tx, inbox) = mpsc::sync_channel(4);
        let service = server.clone();
        let active = enabled.clone();
        thread::Builder::new()
            .name("studio-web".into())
            .spawn(move || {
                let auth = format!("Bearer {token}");
                let mut failures = std::collections::VecDeque::<Instant>::new();
                while active.load(Ordering::Acquire) {
                    let Ok(req) = service.recv() else {
                        break;
                    };
                    if active.load(Ordering::Acquire) {
                        if req.method() == &Method::Post && req.url() == "/api/pair" {
                            let now = Instant::now();
                            failures.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
                            let (status, body) = if failures.len() >= 5 {
                                (
                                    429,
                                    json!({"error":"Too many attempts. Try again in one minute."}),
                                )
                            } else if req.headers().iter().any(|h| {
                                h.field.equiv("X-Pair-Code") && h.value.as_str() == expected_pin
                            }) {
                                (200, json!({"key":token}))
                            } else {
                                failures.push_back(now);
                                (
                                    401,
                                    json!({"error":"Check the eight digits shown in Studio."}),
                                )
                            };
                            respond(req, status, "application/json", body.to_string());
                        } else {
                            handle(req, &auth, &tx, &ctx);
                        }
                    }
                }
            })?;
        Ok(Self {
            link,
            pin,
            code,
            inbox,
            server,
            enabled,
        })
    }
}

impl Remote {
    pub fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
    pub fn controls(&mut self, ui: &mut egui::Ui) {
        ui.collapsing("Remote web control", |ui| {
            if let Some(s) = &self.session {
                ui.label("Scan on the same Wi-Fi to control Studio.");
                let side = s.code.width();
                let cell = (ui.available_width() / (side + 8) as f32)
                    .floor()
                    .clamp(2., 5.);
                let (rect, _) = ui.allocate_exact_size(
                    egui::Vec2::splat((side + 8) as f32 * cell),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(rect, 0., Color32::WHITE);
                for y in 0..side {
                    for x in 0..side {
                        if s.code[(x, y)] == qrcode::Color::Dark {
                            let pos =
                                rect.min + egui::vec2((x + 4) as f32 * cell, (y + 4) as f32 * cell);
                            ui.painter().rect_filled(
                                egui::Rect::from_min_size(pos, egui::Vec2::splat(cell)),
                                0.,
                                Color32::BLACK,
                            );
                        }
                    }
                }
                ui.strong(format!("Pairing code  {}", s.pin));
                ui.label(s.link.split('#').next().unwrap_or_default());
                if ui.button("Copy pairing link").clicked() {
                    ui.ctx().copy_text(s.link.clone());
                }
                if ui.button("Turn off sharing").clicked() {
                    self.session = None;
                }
            } else {
                ui.label(
                    "Anyone with the pairing link can operate sweeps. Use a trusted local network.",
                );
                if ui.button("Share on local network").clicked() {
                    match Session::open(ui.ctx().clone()) {
                        Ok(session) => {
                            self.session = Some(session);
                            self.error.clear();
                        }
                        Err(e) => self.error = e.to_string(),
                    }
                }
                if !self.error.is_empty() {
                    ui.label(&self.error);
                }
            }
        });
    }
}

impl Studio {
    fn web_grid(&mut self, g: GridInput) -> Result<()> {
        let spacing = g
            .step_hz
            .map(crate::spacing::Spacing::in_hz)
            .unwrap_or_default();
        let grid = spacing.grid(&g.start, &g.stop, &g.count, self.limits())?;
        self.spacing = spacing;
        self.start = g.start;
        self.stop = g.stop;
        self.count = grid.count.to_string();
        Ok(())
    }
    fn web_marker(&mut self, edit: MarkerEdit) -> Result<Value> {
        let limits = self.limits();
        match edit {
            MarkerEdit::Visibility { visible } => {
                self.display.hide_markers = !visible;
                return Ok(json!({}));
            }
            MarkerEdit::SetType { id, search } => {
                self.change_marker_type(id, search)?;
                return Ok(json!({}));
            }
            MarkerEdit::Configure { count, search } => {
                self.display.configure_auto(count, search, &self.data)?;
                return Ok(json!({}));
            }
            MarkerEdit::Enable { id, enabled } => {
                self.display
                    .pins
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or_else(|| anyhow!("Marker has been removed"))?
                    .disabled = !enabled;
            }
            MarkerEdit::SaveSet { name } => {
                self.display.save_set(&name)?;
                return Ok(json!({}));
            }
            MarkerEdit::LoadSet { name } => {
                self.display.load_set(&name, &self.data)?;
                return Ok(json!({}));
            }
            MarkerEdit::DeleteSet { name } => {
                ensure!(
                    self.display.marker_sets.remove(name.trim()).is_some(),
                    "Choose an existing set"
                );
            }
            MarkerEdit::Add { hz } => {
                ensure!(limits.contains(hz), "Choose within {limits}");
                self.display.pin(hz);
            }
            MarkerEdit::Move { id, hz } => {
                ensure!(limits.contains(hz), "Choose within {limits}");
                let pin = self
                    .display
                    .pins
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or_else(|| anyhow!("Marker has been removed"))?;
                pin.hz = hz;
                pin.automatic = false;
            }
            MarkerEdit::Remove { id } => self.display.pins.retain(|p| p.id != id),
            MarkerEdit::Clear => self.display.pins.clear(),
            MarkerEdit::Minimum => {
                let (i, p) = self
                    .data
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| View::Swr.value(**p).is_finite())
                    .min_by(|(_, a), (_, b)| View::Swr.value(**a).total_cmp(&View::Swr.value(**b)))
                    .ok_or_else(|| anyhow!("No finite SWR measurement"))?;
                self.display.pin(p.hz);
                self.marker = i;
            }
        }
        self.display.find_markers(&self.data);
        Ok(json!({}))
    }
    pub(crate) fn web_requests(&mut self, ctx: &egui::Context) {
        while let Some(msg) = self
            .remote
            .session
            .as_ref()
            .and_then(|s| s.inbox.try_recv().ok())
        {
            if Instant::now() >= msg.deadline {
                continue;
            }
            let busy = self.closing
                || self.usb.syncing()
                || self.import_job.is_some()
                || self.screens.busy()
                || self.files.busy();
            let result: Result<Value> = match msg.action {
                Action::SyncClock => (|| {
                    ensure!(
                        !busy && !self.demo && self.usb_activity().is_none(),
                        "Wait for an idle instrument"
                    );
                    self.usb.sync_clock()?;
                    ctx.request_repaint();
                    Ok(json!({}))
                })(),
                Action::Panel(input) => self.operate_panel(input).map(|()| json!({})),
                Action::Image => Ok(json!({"frame":self.front.version,"image":self.front.png})),
                Action::Marker(edit) => self.web_marker(edit),
                Action::Grid(g) => (|| {
                    ensure!(
                        !busy && self.job.is_none(),
                        "Finish the active operation first"
                    );
                    self.web_grid(g)?;
                    Ok(json!({}))
                })(),
                Action::State => {
                    let pins:Vec<_>=self.display.pins.iter().map(|pin|{
                        let c=crate::chart::marker_color(pin.id);
                        let sample=crate::settings::nearest(&self.data,pin.hz).map(|i|{let p=self.data[i];[p.hz as f64,View::Swr.value(p),View::S11.value(p),View::S21.value(p)]});
                        json!({"id":pin.id,"hz":pin.hz,"automatic":pin.automatic,"search":pin.automatic.then(||pin.search.unwrap_or(self.display.search)),"peak":pin.peak,"enabled":!pin.disabled,"color":format!("#{:02x}{:02x}{:02x}",c.r(),c.g(),c.b()),"sample":sample})
                    }).collect();
                    let limits = self.limits();
                    let grid = self
                        .spacing
                        .grid(&self.start, &self.stop, &self.count, limits)
                        .ok();
                    Ok(
                        json!({"model":self.usb.model(),"clock":self.usb.clock_state(),"minHz":limits.min,"maxHz":limits.max,"status":self.status,"running":self.job.is_some(),"busy":busy,
                            "ready":self.demo || !self.port.trim().is_empty(),"repeat":self.repeat,
                            "done":self.job.as_ref().map(|j|j.done.load(Ordering::Relaxed)),
                            "total":self.job.as_ref().map(|j|j.total),"source":if self.demo{"Demo"}else{"Instrument"},
                            "usb":self.usb.status_label(self.usb_activity()), "port":self.port, "panelFrame":self.front.version,"panelStatus":self.front.status,"panelBusy":self.front.busy(),"pins":pins,"showMarkers":!self.display.hide_markers,"autoCount":self.display.auto_count(),"autoSearch":self.display.search,"markerSets":self.display.marker_sets.keys().collect::<Vec<_>>(),"step_hz":self.spacing.fixed.then(||self.spacing.step_hz().ok()).flatten(),"traceSource":self.source,"revision":self.remote.revision,"samples":self.data.len(),
                            "start":self.start,"stop":self.stop,"count":grid.map(|g|g.count.to_string()).unwrap_or_else(||self.count.clone())
                        }),
                    )
                }
                Action::Trace => {
                    let n = self.data.len();
                    let k = n.min(2048);
                    let rows: Vec<_> = (0..k)
                        .map(|i| {
                            let p = self.data[((i as u64 * (n - 1) as u64)
                                / k.saturating_sub(1).max(1) as u64)
                                as usize];
                            [
                                p.hz as f64,
                                View::Swr.value(p),
                                View::S11.value(p),
                                View::S21.value(p),
                            ]
                        })
                        .collect();
                    Ok(json!({"revision":self.remote.revision,"rows":rows,
                        "fileEpoch":self.file_epoch,
                        "s21Only": self.data.first().is_some_and(|p|!p.s11.is_finite()),
                        "s11Only": self.data.first().is_some_and(|p|!p.s21.is_finite())}))
                }
                Action::Stop => {
                    self.stop_sweep();
                    Ok(json!({}))
                }
                Action::Start(options) => (|| {
                    ensure!(
                        !busy && self.job.is_none(),
                        "Finish the active operation first"
                    );
                    let old = (
                        self.start.clone(),
                        self.stop.clone(),
                        self.count.clone(),
                        self.spacing.clone(),
                        self.repeat,
                    );
                    if let Some(g) = options.grid {
                        self.web_grid(g)?;
                    }
                    self.repeat = options.repeat;
                    if let Err(e) = self.launch(ctx.clone()) {
                        (self.start, self.stop, self.count, self.spacing, self.repeat) = old;
                        return Err(e);
                    }
                    Ok(json!({}))
                })(),
            };
            let _ = msg.reply.send(match result {
                Ok(v) => (200, v),
                Err(e) => (409, json!({"error":e.to_string()})),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    #[test]
    fn paired_web_client_controls_the_desktop_worker() {
        let ctx = egui::Context::default();
        let mut app = Studio::new();
        app.demo = true;
        let session = Session::open(ctx.clone()).unwrap();
        let port = session.server.server_addr().to_ip().unwrap().port();
        let token = session.link.split_once('#').unwrap().1.to_owned();
        let pin = session.pin.clone();
        app.remote.session = Some(session);
        let call = |app: &mut Studio, method: &str, path: &str, key: &str, options: &str| {
            let request = format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nAuthorization: Bearer {key}\r\nX-Sweep-Settings: {options}\r\nX-Pair-Code: {options}\r\nContent-Length: 0\r\n\r\n"
            );
            let client = thread::spawn(move || {
                let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
                s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                s.write_all(request.as_bytes()).unwrap();
                let mut out = String::new();
                s.read_to_string(&mut out).unwrap();
                out
            });
            while !client.is_finished() {
                app.web_requests(&ctx);
                thread::sleep(Duration::from_millis(2));
            }
            client.join().unwrap()
        };
        assert!(call(&mut app, "POST", "/api/pair", "", "bad").starts_with("HTTP/1.1 401"));
        let paired = call(&mut app, "POST", "/api/pair", "", &pin);
        assert!(paired.starts_with("HTTP/1.1 200") && paired.contains(&token));
        assert!(call(&mut app, "POST", "/api/start", "wrong", "{}").starts_with("HTTP/1.1 401"));
        assert!(call(&mut app, "POST", "/api/clock/sync", "wrong", "").starts_with("HTTP/1.1 401"));
        assert!(call(&mut app, "POST", "/api/clock/sync", &token, "").starts_with("HTTP/1.1 409"));
        let options = r#"{"grid":{"start":"7","stop":"7.3","count":"101"},"repeat":true}"#;
        assert!(call(&mut app, "POST", "/api/start", &token, options).starts_with("HTTP/1.1 200"));
        assert!(app.job.is_some() && app.repeat);
        assert!(call(&mut app, "POST", "/api/start", &token, options).starts_with("HTTP/1.1 409"));
        assert!(call(&mut app, "POST", "/api/stop", &token, "").starts_with("HTTP/1.1 200"));
        assert!(!app.repeat && app.job.as_ref().unwrap().cancel.load(Ordering::Relaxed));
        let _ = app.job.take().unwrap().handle.join();
        assert!(
            call(
                &mut app,
                "POST",
                "/api/start",
                &token,
                r#"{"repeat":false}"#
            )
            .starts_with("HTTP/1.1 200")
        );
        app.raw = Arc::new(app.job.take().unwrap().handle.join().unwrap().unwrap().data);
        app.rebuild();
        let response = call(&mut app, "GET", "/api/trace", &token, "");
        let body: Value = serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
        let rows = body["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 101);
        assert_eq!(rows[0][0], 7e6);
        for (endpoint, payload) in [
            (
                "/api/grid",
                r#"{"start":"7","stop":"7.3","count":"2","step_hz":10000}"#,
            ),
            ("/api/marker", r#"{"op":"add","hz":7110000}"#),
            ("/api/marker", r#"{"op":"move","id":1,"hz":7150000}"#),
        ] {
            assert!(call(&mut app, "POST", endpoint, &token, payload).starts_with("HTTP/1.1 200"));
        }
        assert_eq!(app.count, "31");
        assert_eq!(app.display.pins[0].hz, 7_150_000);
        assert!(
            call(
                &mut app,
                "POST",
                "/api/panel",
                &token,
                r#"{"op":"refresh"}"#
            )
            .starts_with("HTTP/1.1 409")
        );
        assert!(call(&mut app, "GET", "/api/lcd", "wrong", "").starts_with("HTTP/1.1 401"));
        app.remote.session = None;
        let deadline = Instant::now() + Duration::from_secs(3);
        while TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok() {
            assert!(Instant::now() < deadline, "sharing socket remained open");
            thread::sleep(Duration::from_millis(20));
        }
    }
}
