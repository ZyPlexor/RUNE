use std::{borrow::Cow, sync::mpsc::{Receiver, Sender, TryRecvError}, time::{Duration, Instant}};
use eframe::egui::{self, Color32, RichText, Stroke, TextureHandle, TextureOptions};
use crate::{brain::{Command, Event}, config::{ModelProfile, RuntimePaths}, model_setup};

const LAV: Color32 = Color32::from_rgb(0x5b, 0x4a, 0x70);
const WHITE: Color32 = Color32::from_rgb(242, 240, 247);
const DIM: Color32 = Color32::from_rgb(153, 143, 169);
const PANEL: Color32 = Color32::from_rgba_premultiplied(5, 4, 10, 225);
const ACCENT: Color32 = Color32::from_rgb(0xc8, 0xb2, 0xdd);

const SYS_MEMORY: &str = "\u{1}memory";
const SYS_ENGINE: &str = "\u{1}engine";

#[derive(Clone, Copy)]
enum PetMode { Standing, Thinking, Answering, Rest(Instant), Stretch(Instant), Settle(Instant), Sleeping }
struct Mascot { frames: Vec<TextureHandle>, mode: PetMode, last_activity: Instant, tick: u64, last_tick: Instant }
impl Mascot {
    fn new(ctx: &egui::Context) -> Self {
        let files: [&[u8]; 6] = [include_bytes!("../assets/cat_standing.png"), include_bytes!("../assets/cat_thinking.png"), include_bytes!("../assets/cat_answering.png"), include_bytes!("../assets/cat_stand_stretch.png"), include_bytes!("../assets/cat_settling.png"), include_bytes!("../assets/cat_idle.png")];
        let frames = files.iter().enumerate().map(|(i, bytes)| {
            let img = image::load_from_memory(bytes).expect("sprite PNG inválido").to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            ctx.load_texture(format!("cat-{i}"), egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), TextureOptions::NEAREST)
        }).collect();
        Self { frames, mode: PetMode::Standing, last_activity: Instant::now(), tick: 0, last_tick: Instant::now() }
    }
    fn thinking(&mut self) { self.last_activity = Instant::now(); self.mode = PetMode::Thinking; }
    fn answering(&mut self) { self.last_activity = Instant::now(); self.mode = PetMode::Answering; }
    fn finished(&mut self) { self.last_activity = Instant::now(); self.mode = PetMode::Rest(Instant::now()); }
    fn update(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.last_tick) >= Duration::from_millis(100) { self.tick = self.tick.wrapping_add(1); self.last_tick = now; }
        self.mode = match self.mode {
            PetMode::Rest(t) if now.duration_since(t) >= Duration::from_millis(300) => PetMode::Stretch(now),
            PetMode::Stretch(t) if now.duration_since(t) >= Duration::from_millis(450) => PetMode::Settle(now),
            PetMode::Settle(t) if now.duration_since(t) >= Duration::from_millis(200) => PetMode::Sleeping,
            PetMode::Standing if now.duration_since(self.last_activity) >= Duration::from_secs(10) => PetMode::Rest(now),
            other => other,
        };
    }
    fn frame(&self) -> &TextureHandle { &self.frames[match self.mode { PetMode::Thinking => 1, PetMode::Answering if self.tick % 6 < 3 => 2, PetMode::Stretch(_) => 3, PetMode::Settle(_) => 4, PetMode::Sleeping => 5, _ => 0 }] }
    fn label(&self, english: bool) -> &'static str {
        match self.mode {
            PetMode::Thinking => tr(english, "Razonando...", "Thinking..."),
            PetMode::Answering => tr(english, "Respondiendo...", "Answering..."),
            PetMode::Stretch(_) => tr(english, "Estirando", "Stretching"),
            PetMode::Settle(_) => tr(english, "Acomodándose", "Settling"),
            PetMode::Sleeping => tr(english, "zZz  Dormitando", "zZz  Sleeping"),
            _ => tr(english, "En calma", "Idle"),
        }
    }
}

fn tr(english: bool, es: &'static str, en: &'static str) -> &'static str { if english { en } else { es } }

struct App {
    rx: Receiver<Event>, tx: Sender<Command>, messages: Vec<(String, String)>, input: String, pet: Mascot,
    phase: String, busy: bool, ready: bool, speed: u64, disconnected: bool, started: Instant,
    paths: RuntimePaths, english: bool, profile: ModelProfile,
    runtime: Option<crate::model_info::RuntimeInfo>,
    missing_profile: Option<ModelProfile>, warning: bool,
    model_busy: bool, model_target: Option<ModelProfile>,
    model_progress: (u64, Option<u64>), model_error: Option<String>,
    model_tx: Sender<model_setup::Update>, model_rx: Receiver<model_setup::Update>,
    logo: TextureHandle,
}
impl App {
    fn new(cc: &eframe::CreationContext<'_>, rx: Receiver<Event>, tx: Sender<Command>, paths: RuntimePaths) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("pixel".into(), egui::FontData::from_static(include_bytes!("../assets/pixelify-download.ttf")).into());
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0, "pixel".into());
        cc.egui_ctx.set_fonts(fonts);
        let mut visuals = egui::Visuals::dark();
        for widget in [&mut visuals.widgets.noninteractive, &mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active, &mut visuals.widgets.open] { widget.corner_radius = egui::CornerRadius::ZERO; }
        visuals.override_text_color = Some(WHITE); visuals.panel_fill = Color32::TRANSPARENT;
        visuals.window_fill = Color32::BLACK; visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(12, 10, 17);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(21, 17, 28); visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LAV);
        visuals.selection.bg_fill = LAV; cc.egui_ctx.set_visuals(visuals);
        let mut style = (*cc.egui_ctx.style()).clone();
        style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(15.0));
        style.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(15.0));
        cc.egui_ctx.set_style(style);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let logo_img = image::load_from_memory(include_bytes!("../assets/logo.png")).expect("logo PNG inválido").to_rgba8();
        let logo = cc.egui_ctx.load_texture("rune-logo", egui::ColorImage::from_rgba_unmultiplied([logo_img.width() as usize, logo_img.height() as usize], logo_img.as_raw()), TextureOptions::NEAREST);
        let (model_tx, model_rx) = std::sync::mpsc::channel();
        Self { rx, tx, messages: Vec::new(), input: String::new(), pet: Mascot::new(&cc.egui_ctx), phase: "INICIANDO".into(), busy: false, ready: false, speed: 0, disconnected: false, started: Instant::now(), paths, english: false, profile: ModelProfile::Alpha, runtime: None, missing_profile: None, warning: false, model_busy: false, model_target: None, model_progress: (0, None), model_error: None, model_tx, model_rx, logo }
    }
    fn log(&self, msg: &str) { self.paths.log_line(msg); }
    fn context_tokens(&self) -> u32 {
        self.runtime.as_ref().map_or(self.profile.context_tokens(), |info| info.context_tokens)
    }
    fn start_model_setup(&mut self, profile: ModelProfile, source: model_setup::Source) {
        self.log(&format!("start_model_setup({:?})", profile));
        self.model_busy = true; self.model_error = None; self.model_progress = (0, None);
        self.model_target = Some(profile);
        model_setup::start(self.paths.clone(), profile, source, self.english, self.model_tx.clone());
    }
    fn switch_profile(&mut self, target: ModelProfile) {
        self.log(&format!("switch_profile({:?}) desde {:?}", target, self.profile));
        if target == self.profile { return; }
        self.profile = target; self.runtime = None; self.warning = false; self.missing_profile = None; self.model_error = None;
        self.ready = false; self.busy = false; self.phase = "CARGANDO".into(); self.pet.thinking();
        if self.tx.send(Command::SelectProfile(target)).is_err() { self.messages.push(("SYSTEM".into(), SYS_ENGINE.into())); }
    }
    /// Pulsación del conmutador `[ ALPHA | PRO ]`: avisa antes de descargar el modelo pesado.
    fn select_profile(&mut self, target: ModelProfile) {
        self.log(&format!("select_profile({:?}) desde {:?}", target, self.profile));
        if target == self.profile && self.missing_profile.is_none() && !self.warning { return; }
        if !self.paths.model_for(target).is_file() {
            // El motor actual sigue cargado mientras se muestra la advertencia o la pantalla de descarga.
            self.profile = target; self.runtime = None; self.warning = target == ModelProfile::Pro;
            self.missing_profile = Some(target); self.ready = false; self.busy = false;
            self.model_error = None; self.phase = "FALTA MODELO".into();
            return;
        }
        self.switch_profile(target);
    }
    fn back_to_alpha(&mut self) {
        self.warning = false; self.model_error = None; self.profile = ModelProfile::Alpha; self.runtime = None; self.busy = false;
        if self.paths.model_for(ModelProfile::Alpha).is_file() {
            self.missing_profile = None; self.ready = false; self.phase = "CARGANDO".into(); self.pet.thinking();
            let _ = self.tx.send(Command::SelectProfile(ModelProfile::Alpha));
        } else {
            self.missing_profile = Some(ModelProfile::Alpha); self.ready = false; self.phase = "FALTA MODELO".into();
            let _ = self.tx.send(Command::SelectProfile(ModelProfile::Alpha));
        }
    }
    fn confirm_pro_download(&mut self) {
        self.warning = false; self.profile = ModelProfile::Pro; self.missing_profile = Some(ModelProfile::Pro);
        self.ready = false; self.busy = false; self.phase = "FALTA MODELO".into(); self.model_error = None;
        self.start_model_setup(ModelProfile::Pro, model_setup::Source::Download);
    }
    /// Panel bilingüe de advertencia por modelo pesado, con borde ámbar/rojo pixel art.
    fn warning_panel(&mut self, ui: &mut egui::Ui) {
        let en = self.english;
        let amber = Color32::from_rgb(0xd9, 0x8a, 0x2b);
        let red = Color32::from_rgb(0xd9, 0x4c, 0x4c);
        let response = egui::Frame::NONE.fill(Color32::from_rgb(28, 16, 12)).inner_margin(16).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(tr(en,
                "⚠ RUNE PRO: tamaño y requisitos dependen de la versión. El PRO MoE anterior pesa ~17 GB y necesita mucha RAM; un PRO denso puede ser menor. 8 GB de VRAM no garantizan la carga. El progreso mostrará el tamaño verificado del manifiesto. ¿Continuar?",
                "⚠ RUNE PRO: size and requirements depend on the version. The previous MoE PRO is ~17 GB and needs substantial RAM; a dense PRO may be smaller. 8 GB VRAM does not guarantee loading. Progress will show the manifest-verified size. Continue?"))
                .size(18.0).strong().color(amber));
            ui.add_space(14.0);
            ui.horizontal_wrapped(|ui| {
                if pixel_button(ui, tr(en, "[ Continuar descarga ]", "[ Continue download ]"), egui::vec2(210.0, 34.0), true).clicked() {
                    self.confirm_pro_download();
                }
                ui.add_space(8.0);
                if pixel_button(ui, tr(en, "[ Volver a ALPHA ]", "[ Back to ALPHA ]"), egui::vec2(180.0, 34.0), true).clicked() {
                    self.back_to_alpha();
                }
            });
        });
        draw_pixel_frame(ui.painter(), response.response.rect, Color32::TRANSPARENT, amber, red);
    }
    fn events(&mut self) {
        loop { match self.rx.try_recv() {
            Ok(Event::ModelMissing(p)) => {
                self.log(&format!("evento ModelMissing({:?}) perfil={:?}", p, self.profile));
                if p == self.profile {
                    self.missing_profile = Some(p);
                    self.runtime = None;
                    self.ready = false; self.phase = "FALTA MODELO".into();
                    // ALPHA se descarga automáticamente si falta; PRO pide confirmación antes.
                    if !self.model_busy {
                        if p == ModelProfile::Alpha {
                            self.start_model_setup(p, model_setup::Source::Download);
                        } else {
                            self.warning = true;
                        }
                    }
                }
            }
            Ok(Event::Loading(p)) => { self.log(&format!("evento Loading({:?}) perfil={:?}", p, self.profile)); if p == self.profile { self.missing_profile = None; self.ready = false; self.busy = false; self.phase = "CARGANDO".into(); self.pet.thinking(); } }
            Ok(Event::Ready(p, info)) => { self.log(&format!("evento Ready({:?}) perfil={:?}", p, self.profile)); if p == self.profile { self.runtime = Some(info); self.missing_profile = None; self.warning = false; self.ready = true; self.phase = "EN LÍNEA".into(); } }
            Ok(Event::Error(e)) => { self.busy = false; self.phase = "ATENCIÓN".into(); self.messages.push(("SYSTEM".into(), e)); self.pet.finished(); }
            Ok(Event::Delta(s)) => { self.phase = "RESPONDIENDO".into(); self.pet.answering(); if let Some((role, text)) = self.messages.last_mut() { if role == "RUNE" { text.push_str(&s); } } }
            Ok(Event::Done) => { self.busy = false; self.phase = "EN LÍNEA".into(); self.pet.finished(); }
            Ok(Event::History(h)) => { self.messages = h.into_iter().map(|m| (match m.role.as_str() { "user" => "USER", "assistant" => "RUNE", _ => "SYSTEM" }.into(), m.content)).collect(); }
            Ok(Event::Phase(s)) => { self.phase = s.into(); if s.contains("RESPONDIENDO") { self.pet.answering(); } else { self.pet.thinking(); } }
            Ok(Event::Stats(n)) => self.speed = n,
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => { if !self.disconnected { self.disconnected = true; self.busy = false; self.ready = false; self.phase = "DESCONECTADO".into(); } break; }
        } }
        while let Ok(update) = self.model_rx.try_recv() {
            match update {
                model_setup::Update::Progress(done, total) => self.model_progress = (done, total),
                model_setup::Update::Finished(result) => {
                    self.model_busy = false;
                    let target = self.model_target.take();
                    match result {
                        Ok(true) => {
                            if let Some(t) = target {
                                if t == self.profile {
                                    self.missing_profile = None; self.phase = "INICIANDO".into(); self.pet.thinking();
                                    let _ = self.tx.send(Command::SelectProfile(t));
                                }
                            }
                        }
                        Ok(false) => {},
                        Err(error) => { self.model_error = Some(error); }
                    }
                }
            }
        }
    }
    fn submit(&mut self, text: String) {
        let text = text.trim().to_string(); if text.is_empty() { return; }
        if text == "/memoria" { self.messages.push(("SYSTEM".into(), SYS_MEMORY.into())); return; }
        if text == "/limpiar" { if self.ready && !self.busy { if self.tx.send(Command::Clear).is_err() { self.messages.push(("SYSTEM".into(), SYS_ENGINE.into())); } } return; }
        if !self.ready || self.busy { return; }
        if self.tx.send(Command::Prompt(text.clone(), self.english)).is_err() { self.messages.push(("SYSTEM".into(), SYS_ENGINE.into())); return; }
        self.messages.push(("USER".into(), text)); self.messages.push(("RUNE".into(), String::new())); self.busy = true; self.speed = 0; self.phase = "PREPARANDO CONTEXTO".into(); self.pet.thinking();
    }
}

fn status_label(english: bool, text: &str) -> String {
    if !english { return text.to_owned(); }
    match text {
        "INICIANDO" => "STARTING", "EN LÍNEA" => "ONLINE", "ATENCIÓN" => "ATTENTION",
        "RESPONDIENDO" => "ANSWERING", "RAZONANDO" => "THINKING", "PREPARANDO CONTEXTO" => "PREPARING CONTEXT",
        "DESCONECTADO" => "DISCONNECTED", "FALTA MODELO" => "MODEL MISSING", "CARGANDO" => "LOADING", _ => text,
    }.to_owned()
}

fn context_label(tokens: u32) -> String {
    if tokens % 1024 == 0 { format!("{}K", tokens / 1024) }
    else { crate::config::format_number(tokens as u64) }
}

/// Selector pixel art `[ ALPHA | PRO ]` del panel del núcleo.
fn profile_switch(ui: &mut egui::Ui, active: ModelProfile, enabled: bool) -> Option<ModelProfile> {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(190.0, 30.0), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let hover = enabled && response.hovered();
    draw_pixel_frame(ui.painter(), rect, if hover { Color32::from_rgb(36, 27, 49) } else { Color32::from_rgb(20, 15, 29) }, if enabled { LAV } else { Color32::from_rgb(58, 48, 72) }, if enabled { ACCENT } else { LAV });
    let font = egui::FontId::proportional(15.0);
    let parts = [
        ("[", DIM),
        (" ALPHA ", if active == ModelProfile::Alpha { WHITE } else { DIM }),
        ("|", LAV),
        (" PRO ", if active == ModelProfile::Pro { WHITE } else { DIM }),
        ("]", DIM),
    ];
    let galleys: Vec<_> = parts.iter().map(|(s, c)| ui.painter().layout_no_wrap((*s).to_owned(), font.clone(), *c)).collect();
    let total: f32 = galleys.iter().map(|g| g.size().x).sum();
    let mut x = rect.center().x - total / 2.0;
    for g in galleys { let w = g.size().x; let h = g.size().y; ui.painter().galley(egui::pos2(x, rect.center().y - h / 2.0), g, WHITE); x += w; }
    if enabled && response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() { return Some(if pos.x >= rect.center().x { ModelProfile::Pro } else { ModelProfile::Alpha }); }
    }
    None
}

fn draw_pixel_frame(p: &egui::Painter, rect: egui::Rect, fill: Color32, border_color: Color32, corner_accent: Color32) {
    p.rect_filled(rect, 0.0, fill);
    for r in [egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.top() + 1.0)), egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 1.0), rect.max), egui::Rect::from_min_max(rect.min, egui::pos2(rect.left() + 1.0, rect.bottom())), egui::Rect::from_min_max(egui::pos2(rect.right() - 1.0, rect.top()), rect.max)] { p.rect_filled(r, 0.0, border_color); }
    for at in [rect.min, egui::pos2(rect.right() - 3.0, rect.top()), egui::pos2(rect.left(), rect.bottom() - 3.0), rect.max - egui::vec2(3.0, 3.0)] {
        p.rect_filled(egui::Rect::from_min_size(at, egui::vec2(3.0, 3.0)), 0.0, corner_accent);
    }
}
fn panel_frame() -> egui::Frame { egui::Frame::NONE.fill(PANEL).inner_margin(12) }
fn panel_border(ui: &egui::Ui, rect: egui::Rect) { draw_pixel_frame(ui.painter(), rect, Color32::TRANSPARENT, LAV, ACCENT); }
fn pixel_button(ui: &mut egui::Ui, label: &str, size: egui::Vec2, enabled: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let hover = enabled && (response.hovered() || response.has_focus());
    let fill = if hover { Color32::from_rgb(53, 40, 66) } else { Color32::from_rgb(20, 15, 29) };
    draw_pixel_frame(ui.painter(), rect, fill, if hover { ACCENT } else { LAV }, if enabled { ACCENT } else { LAV });
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(15.0), if enabled { WHITE } else { DIM });
    response
}
/// Selector compacto `[ ES | EN ]`; la mitad activa se resalta y se cambia con un clic.
fn language_switch(ui: &mut egui::Ui, english: &mut bool) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(112.0, 28.0), egui::Sense::click());
    let hover = response.hovered();
    draw_pixel_frame(ui.painter(), rect, if hover { Color32::from_rgb(36, 27, 49) } else { Color32::from_rgb(20, 15, 29) }, LAV, ACCENT);
    let font = egui::FontId::proportional(15.0);
    let parts: [(&str, Color32); 5] = [
        ("[", DIM),
        (" ES ", if *english { DIM } else { WHITE }),
        ("|", LAV),
        (" EN ", if *english { WHITE } else { DIM }),
        ("]", DIM),
    ];
    let galleys: Vec<_> = parts.iter().map(|(s, c)| ui.painter().layout_no_wrap((*s).to_owned(), font.clone(), *c)).collect();
    let total: f32 = galleys.iter().map(|g| g.size().x).sum();
    let mut x = rect.center().x - total / 2.0;
    for g in galleys {
        let w = g.size().x;
        let h = g.size().y;
        ui.painter().galley(egui::pos2(x, rect.center().y - h / 2.0), g, WHITE);
        x += w;
    }
    if response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            *english = pos.x >= rect.center().x;
        } else {
            *english = !*english;
        }
    }
}
fn pixel_progress(ui: &mut egui::Ui, fraction: f32, width: f32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    draw_pixel_frame(ui.painter(), rect, Color32::from_rgb(12, 9, 17), LAV, ACCENT);
    let inner = rect.shrink(4.0);
    let segments = 24usize;
    let gap = 2.0;
    let seg_w = ((inner.width() - gap * (segments - 1) as f32) / segments as f32).max(1.0);
    let lit = (fraction.clamp(0.0, 1.0) * segments as f32).round() as usize;
    for i in 0..segments {
        let r = egui::Rect::from_min_size(egui::pos2(inner.left() + i as f32 * (seg_w + gap), inner.top()), egui::vec2(seg_w, inner.height()));
        ui.painter().rect_filled(r, 0.0, if i < lit { ACCENT } else { Color32::from_rgb(34, 26, 47) });
    }
}
fn draw_space(ctx: &egui::Context, screen: egui::Rect, time: f32) {
    let p = ctx.layer_painter(egui::LayerId::background());
    p.rect_filled(screen, 0.0, Color32::BLACK);
    let mouse = ctx.input(|i| i.pointer.hover_pos()).unwrap_or(screen.center());
    let parallax = (mouse - screen.center()) * 0.012;
    let center = screen.min + egui::vec2(screen.width() * 0.68, screen.height() * 0.34) + parallax * 0.35;
    for y in -42_i32..42 { for x in -90_i32..90 {
        let d = (x as f32 / 90.0).powi(2) + (y as f32 / 42.0).powi(2);
        let hash = ((x.wrapping_mul(73) ^ y.wrapping_mul(151) ^ (x * y).wrapping_mul(7)) & 255) as f32 / 255.0;
        if d < 1.0 && hash < (1.0 - d) * 0.24 && (x + y) % 2 == 0 {
            let color = if hash < 0.012 { Color32::from_rgb(0xc8, 0x96, 0xd8) } else if hash < 0.06 { LAV } else { Color32::from_rgb(0x16, 0x11, 0x24) };
            p.rect_filled(egui::Rect::from_min_size(center + egui::vec2(x as f32 * 3.0, y as f32 * 3.0), egui::vec2(2.0, 2.0)), 0.0, color);
        }
    } }
    for (base, radius, shift) in [(egui::vec2(0.83, 0.24), 16_i32, 0.5_f32), (egui::vec2(0.15, 0.70), 10_i32, 0.8_f32)] {
        let c = screen.min + egui::vec2(screen.width() * base.x, screen.height() * base.y) + parallax * shift;
        for y in -radius..=radius { for x in -radius..=radius {
            if x * x + y * y <= radius * radius && (x + y + radius) % 4 != 0 {
                let color = if x + y < -radius / 2 { LAV } else if x + y < radius / 2 { Color32::from_rgb(52, 40, 71) } else { Color32::from_rgb(26, 20, 40) };
                p.rect_filled(egui::Rect::from_min_size(c + egui::vec2(x as f32 * 2.0, y as f32 * 2.0), egui::vec2(2.0, 2.0)), 0.0, color);
            }
        } }
    }
    for i in 0..95 {
        let x = ((i * 137 + 31) % 997) as f32 / 997.0;
        let y = (((i * 283 + 47) % 991) as f32 / 991.0 + time * (0.0005 + (i % 3) as f32 * 0.0003)).fract();
        let pos = screen.min + egui::vec2(x * screen.width(), y * screen.height()) + parallax * (0.4 + (i % 3) as f32 * 0.4);
        let bright = (time * 1.2 + i as f32).sin() > 0.55;
        let size = if bright { 2.0 } else { 1.0 };
        p.rect_filled(egui::Rect::from_min_size(egui::pos2(pos.x.round(), pos.y.round()), egui::vec2(size, size)), 0.0, if bright { ACCENT } else { LAV });
    }
    if ctx.input(|i| i.pointer.hover_pos()).is_some() {
        let q = mouse + egui::vec2(13.0, 10.0);
        p.rect_filled(egui::Rect::from_min_size(q + egui::vec2(2.0, 0.0), egui::vec2(2.0, 6.0)), 0.0, ACCENT);
        p.rect_filled(egui::Rect::from_min_size(q + egui::vec2(0.0, 2.0), egui::vec2(6.0, 2.0)), 0.0, ACCENT);
        p.rect_filled(egui::Rect::from_min_size(q + egui::vec2(9.0, 7.0), egui::vec2(2.0, 2.0)), 0.0, LAV);
    }
}

fn localize_system<'a>(text: &'a str, english: bool) -> Cow<'a, str> {
    if text == SYS_MEMORY {
        return Cow::Borrowed(tr(english, "La memoria persistente se guarda en data/memoria.json.", "Persistent memory is stored in data/memoria.json."));
    }
    if text == SYS_ENGINE {
        return Cow::Borrowed(tr(english, "El motor no está disponible.", "The engine is not available."));
    }
    if !english { return Cow::Borrowed(text); }
    match text {
        "El prompt excede el contexto disponible; usa /limpiar para empezar de nuevo" => Cow::Borrowed("The prompt exceeds the available context; use /limpiar to start over"),
        "Falló la codificación del prompt" => Cow::Borrowed("Prompt encoding failed"),
        _ => {
            if let Some(rest) = text.strip_prefix("No se pudo iniciar el motor: ") { Cow::Owned(format!("Could not start the engine: {rest}")) }
            else if let Some(rest) = text.strip_prefix("No se pudo cargar ") { Cow::Owned(format!("Could not load {rest}")) }
            else if let Some(rest) = text.strip_prefix("No se pudo reservar el contexto Vulkan para ") { Cow::Owned(format!("Could not allocate the Vulkan context for {rest}")) }
            else if let Some(rest) = text.strip_prefix("No se pudo inicializar Vulkan: ") { Cow::Owned(format!("Could not initialize Vulkan: {rest}")) }
            else if let Some(rest) = text.strip_prefix("Falló la plantilla de conversación: ") { Cow::Owned(format!("Conversation template failed: {rest}")) }
            else if let Some((left, right)) = text.split_once(": fallo del motor: ") { Cow::Owned(format!("{left}: engine failure: {right}")) }
            else if let Some((name, _)) = text.split_once(" no está disponible; ") { Cow::Owned(format!("{name} is not available; select a profile or retry")) }
            else { Cow::Borrowed(text) }
        }
    }
}

fn content(ui: &mut egui::Ui, text: &str, english: bool) {
    for (i, part) in text.split("```").enumerate() {
        if i % 2 == 0 { if !part.is_empty() { ui.label(part); } } else {
            let code = egui::Frame::NONE.fill(Color32::from_rgb(0x0b, 0x09, 0x10)).inner_margin(10).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if pixel_button(ui, tr(english, "[ Copiar ]", "[ Copy ]"), egui::vec2(88.0, 26.0), true).clicked() { ui.ctx().copy_text(part.to_owned()); }
                ui.add(egui::Label::new(RichText::new(part).monospace()).selectable(true));
            });
            panel_border(ui, code.response.rect);
        }
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.events(); self.pet.update(); ctx.request_repaint_after(Duration::from_millis(16));
        let screen = ctx.screen_rect();
        let time = self.started.elapsed().as_secs_f32();
        draw_space(ctx, screen, time);
        let borders = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("pixel-borders")));
        let en = self.english;
        let online = self.ready && !self.busy;
        let status = status_label(en, &self.phase);
        let speed = self.speed;
        let configured_context = self.context_tokens();
        let logo = &self.logo;
        let hud = egui::TopBottomPanel::top("hud").frame(panel_frame()).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::Image::new(logo).fit_to_exact_size(egui::vec2(24.0, 24.0)));
                ui.label(RichText::new("[ RUNE ]").size(22.0).strong());
                ui.add_space(16.0);
                ui.label(RichText::new(self.profile.label()).color(DIM));
                ui.add_space(16.0);
                let color = if online { Color32::from_rgb(141, 221, 182) } else { LAV };
                let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 0.0, color);
                ui.label(RichText::new(status).color(WHITE));
                ui.add_space(16.0);
                ui.label(format!("{speed} tok/s"));
                ui.add_space(12.0);
                language_switch(ui, &mut self.english);
            });
            ui.add_space(8.0);
            let char_count = self.messages.iter().map(|(_, s)| s.len()).fold(0usize, usize::saturating_add);
            let estimated_tokens = i64::try_from(char_count / 4).unwrap_or(i64::MAX);
            let used = estimated_tokens.max(0);
            let context_tokens = configured_context;
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(tr(en, "Contexto estimado", "Estimated context")).color(DIM));
                let (rect, _) = ui.allocate_exact_size(egui::vec2(150.0, 9.0), egui::Sense::hover());
                let ratio = (used as f64 / context_tokens.max(1) as f64).clamp(0.0, 1.0) as f32;
                for i in 0..20 { let r = egui::Rect::from_min_size(egui::pos2(rect.left() + i as f32 * 7.5, rect.top()), egui::vec2(5.0, 9.0)); ui.painter().rect_filled(r, 0.0, if (i as f32) < ratio * 20.0 { WHITE } else { LAV }); }
                ui.label(format!("{} / {}", crate::config::format_number(used.unsigned_abs()), crate::config::format_number(context_tokens as u64)));
            });
        });
        draw_pixel_frame(&borders, hud.response.rect, Color32::TRANSPARENT, LAV, ACCENT);
        let composer = egui::TopBottomPanel::bottom("composer").frame(panel_frame()).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(tr(en, "[ Comando ]", "[ Command ]")).color(DIM).strong());
                if ctx.screen_rect().width() <= 700.0 {
                    if pixel_button(ui, "[ /limpiar ]", egui::vec2(105.0, 30.0), self.ready && !self.busy).clicked() { self.submit("/limpiar".into()); }
                    if pixel_button(ui, "[ /memoria ]", egui::vec2(110.0, 30.0), true).clicked() { self.submit("/memoria".into()); }
                }
            });
            let send_key = ui.memory(|m| m.has_focus(egui::Id::new("message_input"))) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            let input = egui::Frame::NONE.fill(Color32::from_rgb(12, 9, 17)).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(">").color(ACCENT).size(18.0));
                    let width = (ui.available_width() - 96.0).max(50.0);
                    let response = ui.add_sized([width, 40.0], egui::TextEdit::multiline(&mut self.input).frame(false).font(egui::TextStyle::Body).id(egui::Id::new("message_input")).hint_text(tr(self.english, "Escribe un mensaje a RUNE...", "Write a message to RUNE...")).desired_rows(2));
                    let send_label = tr(self.english, "[ Enviar ]", "[ Send ]");
                    let clicked = pixel_button(ui, send_label, egui::vec2(88.0, 40.0), self.ready && !self.busy).clicked();
                    if (send_key || clicked) && self.ready && !self.busy { let text = std::mem::take(&mut self.input); self.submit(text); response.request_focus(); }
                });
            });
            panel_border(ui, input.response.rect);
            ui.label(RichText::new(tr(self.english, "Enter: enviar  |  Shift+Enter: nueva línea", "Enter: send  |  Shift+Enter: new line")).color(DIM));
        });
        draw_pixel_frame(&borders, composer.response.rect, Color32::TRANSPARENT, LAV, ACCENT);
        if ctx.screen_rect().width() > 700.0 {
            let mascot_panel = egui::SidePanel::left("mascot").resizable(false).exact_width(240.0).frame(panel_frame()).show(ctx, |ui| {
                ui.label(RichText::new(tr(self.english, "[ Cabina RUNE ]", "[ RUNE Cabin ]")).color(DIM).strong()); ui.add_space(8.0);
                ui.vertical_centered(|ui| { ui.add(egui::Image::new(self.pet.frame()).fit_to_exact_size(egui::vec2(150.0, 150.0))); ui.add_space(6.0); ui.label(RichText::new(self.pet.label(self.english)).color(WHITE)); });
                ui.add_space(12.0); ui.separator(); ui.add_space(8.0); ui.label(RichText::new(tr(self.english, "[ Núcleo ]", "[ Core ]")).color(DIM).strong()); ui.add_space(8.0);
                ui.label(RichText::new(format!("{} · {}", self.profile.label(), context_label(self.context_tokens()))).color(WHITE).strong());
                ui.add_space(6.0);
                if let Some(target) = profile_switch(ui, self.profile, !self.model_busy && !self.busy && !self.warning) { self.select_profile(target); }
                ui.add_space(8.0);
                let mut lines: Vec<String> = vec![
                    tr(self.english, "Backend: Vulkan", "Backend: Vulkan").to_string(),
                    tr(self.english, "Caché KV: Q4_0", "KV cache: Q4_0").to_string(),
                    format!("{}: {}", tr(self.english, "Contexto", "Context"), context_label(self.context_tokens())),
                ];
                if let Some(info) = &self.runtime {
                    lines.push(format!("{}: {}", tr(self.english, "Arquitectura", "Architecture"), info.architecture));
                    lines.push(format!("{}: {}", tr(self.english, "Capas GPU solicitadas", "Requested GPU layers"), info.gpu_layers));
                    if info.is_moe {
                        lines.push(tr(self.english, "Expertos MoE: CPU/RAM", "MoE experts: CPU/RAM").to_string());
                        lines.push(format!("{}: {}", tr(self.english, "Hilos CPU", "CPU threads"), num_cpus::get_physical().max(1)));
                    } else {
                        lines.push(tr(self.english, "Modelo denso", "Dense model").to_string());
                    }
                }
                for text in lines { ui.label(RichText::new(text).color(WHITE)); ui.add_space(4.0); }
                ui.add_space(8.0); ui.separator(); ui.add_space(8.0);
                let button_width = ui.available_width();
                if pixel_button(ui, "[ /limpiar ]", egui::vec2(button_width, 32.0), self.ready && !self.busy).clicked() { self.submit("/limpiar".into()); }
                ui.add_space(5.0);
                if pixel_button(ui, "[ /memoria ]", egui::vec2(button_width, 32.0), true).clicked() { self.submit("/memoria".into()); }
            });
            draw_pixel_frame(&borders, mascot_panel.response.rect, Color32::TRANSPARENT, LAV, ACCENT);
        }
        let console = egui::CentralPanel::default().frame(panel_frame()).show(ctx, |ui| {
            if self.warning {
                self.warning_panel(ui);
                return;
            }
            if let Some(missing) = self.missing_profile {
                ui.label(RichText::new(format!("{} · {}", tr(self.english, "Falta el modelo GGUF", "GGUF model missing"), missing.label())).size(20.0).strong());
                ui.add_space(6.0);
                let gb = model_setup::download_size(missing) as f64 / 1_000_000_000.0;
                if self.english {
                    ui.label(format!("Download a model or choose a local GGUF. Previous version: ~{gb:.1} GB; the new version may differ. Progress uses the verified size. Files are copied to models/."));
                } else {
                    ui.label(format!("Descarga un modelo o elige un GGUF local. Versión anterior: ~{gb:.1} GB; la nueva puede variar. El progreso usa el tamaño verificado. Se copia a models/."));
                }
                ui.add_space(12.0);
                if pixel_button(ui, tr(self.english, "[ Descargar ]", "[ Download ]"), egui::vec2(150.0, 32.0), !self.model_busy && model_setup::download_size(missing) > 0).clicked() {
                    self.start_model_setup(missing, model_setup::Source::Download);
                }
                ui.add_space(8.0);
                if pixel_button(ui, tr(self.english, "[ Elegir GGUF ]", "[ Choose GGUF ]"), egui::vec2(165.0, 32.0), !self.model_busy).clicked() {
                    self.start_model_setup(missing, model_setup::Source::Local);
                }
                if missing == ModelProfile::Pro && !self.model_busy {
                    ui.add_space(8.0);
                    if pixel_button(ui, tr(self.english, "[ Volver a ALPHA ]", "[ Back to ALPHA ]"), egui::vec2(190.0, 32.0), true).clicked() {
                        self.back_to_alpha();
                    }
                }
                if self.model_busy {
                    let (done, total) = self.model_progress;
                    let fraction = total.filter(|n| *n > 0).map(|n| (done as f64 / n as f64).min(1.0) as f32).unwrap_or(0.0);
                    ui.add_space(10.0);
                    let label = match total.filter(|n| *n > 0) {
                        Some(n) => format!("{} {:.1} / {:.1} MiB", tr(self.english, "Procesando:", "Processing:"), done as f64 / 1_048_576.0, n as f64 / 1_048_576.0),
                        None => format!("{} {:.1} MiB", tr(self.english, "Procesando:", "Processing:"), done as f64 / 1_048_576.0),
                    };
                    ui.label(label);
                    ui.add_space(6.0);
                    pixel_progress(ui, fraction, ui.available_width().min(420.0), 20.0);
                }
                if let Some(error) = &self.model_error { ui.add_space(8.0); ui.colored_label(Color32::from_rgb(255, 153, 166), error); }
                return;
            }
            ui.label(RichText::new(tr(en, "[ Consola ]", "[ Console ]")).color(DIM).strong()); ui.add_space(8.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if self.messages.is_empty() { ui.label(RichText::new(tr(en, "Escribe un mensaje para comenzar.", "Write a message to get started.")).color(DIM)); }
                for (role, text) in &self.messages {
                    let user = role == "USER"; let assistant = role == "RUNE";
                    egui::Frame::NONE.fill(if user { Color32::from_rgb(0x12, 0x0e, 0x1a) } else { Color32::TRANSPARENT }).inner_margin(egui::Margin::symmetric(10, 0)).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if assistant { let r = ui.max_rect(); ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(r.left() - 8.0, r.top()), egui::vec2(2.0, 24.0)), 0.0, Color32::from_rgb(197, 165, 234)); }
                        let title = if user { tr(en, "> Tú", "> You") } else if assistant { ":: RUNE" } else { tr(en, ":: Sistema", ":: System") };
                        ui.label(RichText::new(title).color(if assistant { Color32::from_rgb(197, 165, 234) } else { DIM }).strong());
                        if assistant {
                            content(ui, text.trim(), en);
                        } else if role == "SYSTEM" {
                            content(ui, &localize_system(text, en), en);
                        } else {
                            content(ui, text, en);
                        }
                    }); ui.add_space(8.0);
                }
            });
        });
        draw_pixel_frame(&borders, console.response.rect, Color32::TRANSPARENT, LAV, ACCENT);
    }
}
pub fn run(rx: Receiver<Event>, tx: Sender<Command>, paths: RuntimePaths) -> eframe::Result<()> {
    let icon = image::load_from_memory(include_bytes!("../assets/rune.ico")).ok().map(|i| { let i = i.to_rgba8(); egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() } });
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([1100.0, 760.0]).with_min_inner_size([480.0, 420.0]);
    if let Some(icon) = icon { viewport = viewport.with_icon(icon); }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("RUNE", options, Box::new(move |cc| Ok(Box::new(App::new(cc, rx, tx, paths)))))
}
