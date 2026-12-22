#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::{fs::{self, OpenOptions}, io::Write, path::{Path, PathBuf}, process::Command, sync::mpsc::{self, Receiver, Sender}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use eframe::egui::{self, Color32, RichText, TextureHandle, TextureOptions};

static RUNE_EXE: &[u8] = include_bytes!("../../target/release/rune.exe");
const LAV: Color32 = Color32::from_rgb(0x6e, 0x5a, 0x8a);
const LIGHT: Color32 = Color32::from_rgb(0xc8, 0xb2, 0xdd);
const WHITE: Color32 = Color32::from_rgb(0xf2, 0xf0, 0xf7);
const DIM: Color32 = Color32::from_rgb(0xa5, 0x96, 0xb2);

fn pixel_frame(p: &egui::Painter, rect: egui::Rect, fill: Color32) {
    p.rect_filled(rect, 0.0, fill);
    for bar in [egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), 1.0)), egui::Rect::from_min_size(egui::pos2(rect.left(), rect.bottom()-1.0), egui::vec2(rect.width(), 1.0)), egui::Rect::from_min_size(rect.min, egui::vec2(1.0, rect.height())), egui::Rect::from_min_size(egui::pos2(rect.right()-1.0, rect.top()), egui::vec2(1.0, rect.height()))] { p.rect_filled(bar, 0.0, LAV); }
    for at in [rect.min, egui::pos2(rect.right()-3.0,rect.top()), egui::pos2(rect.left(),rect.bottom()-3.0), rect.max-egui::vec2(3.0,3.0)] { p.rect_filled(egui::Rect::from_min_size(at,egui::vec2(3.0,3.0)),0.0,LIGHT); }
}
fn button(ui: &mut egui::Ui, label: &str, width: f32, enabled: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 36.0), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let fill = if enabled && (response.hovered() || response.has_focus()) { Color32::from_rgb(55,40,69) } else { Color32::from_rgb(20,15,29) };
    pixel_frame(ui.painter(), rect, fill);
    ui.painter().text(rect.center(),egui::Align2::CENTER_CENTER,label,egui::FontId::proportional(16.0),if enabled { WHITE } else { DIM });
    response
}
#[derive(Clone, Copy, PartialEq)]
enum Language { Es, En }
impl Language { fn t(self, es: &'static str, en: &'static str) -> &'static str { if self == Self::Es { es } else { en } } }
fn language_selector(ui: &mut egui::Ui, language: &mut Language) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(112.0, 36.0), egui::Sense::click());
    let hover = response.hovered();
    pixel_frame(ui.painter(), rect, if hover { Color32::from_rgb(55, 40, 69) } else { Color32::from_rgb(20, 15, 29) });
    let font = egui::FontId::proportional(16.0);
    let parts = [("[", DIM), (" ES ", if *language == Language::Es { WHITE } else { DIM }), ("|", LAV), (" EN ", if *language == Language::En { WHITE } else { DIM }), ("]", DIM)];
    let galleys: Vec<_> = parts.iter().map(|(s, c)| ui.painter().layout_no_wrap((*s).to_owned(), font.clone(), *c)).collect();
    let total: f32 = galleys.iter().map(|g| g.size().x).sum();
    let mut x = rect.center().x - total / 2.0;
    for g in galleys { let w = g.size().x; let h = g.size().y; ui.painter().galley(egui::pos2(x, rect.center().y - h / 2.0), g, WHITE); x += w; }
    if response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() { *language = if pos.x >= rect.center().x { Language::En } else { Language::Es }; }
        else { *language = if *language == Language::Es { Language::En } else { Language::Es }; }
    }
}
#[derive(PartialEq)]
enum Step { Configure, Installing, Complete }
#[derive(Clone, Copy)]
enum Phase { Prepare, Copy, Menu, Desktop, Done }
impl Phase {
    fn text(self, l: Language) -> &'static str { match self { Self::Prepare => l.t("Preparando carpetas...", "Preparing folders..."), Self::Copy => l.t("Extrayendo rune.exe...", "Extracting rune.exe..."), Self::Menu => l.t("Creando acceso en Menú Inicio...", "Creating Start menu shortcut..."), Self::Desktop => l.t("Creando acceso en el Escritorio...", "Creating desktop shortcut..."), Self::Done => l.t("Instalación terminada", "Installation complete") } }
}
enum Message { Folder(Result<Option<PathBuf>, String>), Progress(f32, Phase), Finished(Result<PathBuf, String>) }
struct Installer { step: Step, language: Language, directory: String, desktop: bool, selecting: bool, progress: f32, phase: Phase, error: Option<String>, installed: Option<PathBuf>, tx: Sender<Message>, rx: Receiver<Message>, logo: TextureHandle, cat: Vec<TextureHandle>, start: Instant }
fn texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> TextureHandle {
    let image = image::load_from_memory(bytes).expect("Invalid embedded image").to_rgba8();
    let size = [image.width() as usize,image.height() as usize];
    ctx.load_texture(name,egui::ColorImage::from_rgba_unmultiplied(size,image.as_raw()),TextureOptions::NEAREST)
}
impl Installer {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("pixel".into(),egui::FontData::from_static(include_bytes!("../../assets/pixelify-download.ttf")).into());
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0,"pixel".into());
        cc.egui_ctx.set_fonts(fonts);
        let mut visuals=egui::Visuals::dark(); visuals.override_text_color=Some(WHITE); visuals.panel_fill=Color32::BLACK; visuals.extreme_bg_color=Color32::from_rgb(12,9,17);
        for w in [&mut visuals.widgets.noninteractive,&mut visuals.widgets.inactive,&mut visuals.widgets.hovered,&mut visuals.widgets.active,&mut visuals.widgets.open] { w.corner_radius=egui::CornerRadius::ZERO; }
        cc.egui_ctx.set_visuals(visuals);
        let mut style=(*cc.egui_ctx.style()).clone(); style.text_styles.insert(egui::TextStyle::Body,egui::FontId::proportional(16.0)); style.text_styles.insert(egui::TextStyle::Button,egui::FontId::proportional(16.0)); cc.egui_ctx.set_style(style);
        let logo=texture(&cc.egui_ctx,"rune-logo",include_bytes!("../../assets/logo.png"));
        let cat=[include_bytes!("../../assets/cat_standing.png").as_slice(),include_bytes!("../../assets/cat_thinking.png").as_slice(),include_bytes!("../../assets/cat_answering.png").as_slice(),include_bytes!("../../assets/cat_stand_stretch.png").as_slice(),include_bytes!("../../assets/cat_settling.png").as_slice(),include_bytes!("../../assets/cat_idle.png").as_slice()].iter().enumerate().map(|(i,b)|texture(&cc.egui_ctx,&format!("cat-{i}"),b)).collect();
        let (tx,rx)=mpsc::channel();
        let directory=std::env::var_os("LOCALAPPDATA").map(PathBuf::from).map(|p|p.join("Programs").join("RUNE").to_string_lossy().into_owned()).unwrap_or_default();
        Self { step:Step::Configure,language:Language::Es,directory,desktop:true,selecting:false,progress:0.0,phase:Phase::Prepare,error:None,installed:None,tx,rx,logo,cat,start:Instant::now() }
    }
    fn choose_folder(&mut self) { self.selecting=true; self.error=None; let tx=self.tx.clone(); let language=self.language; std::thread::spawn(move|| { let _=tx.send(Message::Folder(choose_folder(language))); }); }
    fn start_install(&mut self) {
        let path=PathBuf::from(self.directory.trim());
        if !path.is_absolute() { self.error=Some("PATH_NOT_ABSOLUTE".into()); return; }
        self.step=Step::Installing; self.progress=0.0; self.error=None; self.phase=Phase::Prepare;
        let tx=self.tx.clone(); let desktop=self.desktop;
        std::thread::spawn(move|| { let result=install(&path,desktop,&tx); let _=tx.send(Message::Finished(result)); });
    }
    fn poll(&mut self) { while let Ok(msg)=self.rx.try_recv() { match msg {
        Message::Folder(result)=>{ self.selecting=false; match result { Ok(Some(p))=>self.directory=p.to_string_lossy().into_owned(),Ok(None)=>{},Err(e)=>self.error=Some(e) } },
        Message::Progress(p,phase)=>{self.progress=p;self.phase=phase;},
        Message::Finished(result)=>match result { Ok(path)=>{self.installed=Some(path);self.progress=1.0;self.step=Step::Complete;},Err(e)=>{self.error=Some(e);self.step=Step::Configure;} },
    } } }
}
impl eframe::App for Installer {
    fn update(&mut self,ctx:&egui::Context,_frame:&mut eframe::Frame) {
        self.poll(); ctx.request_repaint_after(Duration::from_millis(100));
        let screen=ctx.screen_rect(); let p=ctx.layer_painter(egui::LayerId::background()); p.rect_filled(screen,0.0,Color32::BLACK); let seconds=self.start.elapsed().as_secs_f32();
        for i in 0..100 { let x=((i*137+31)%997) as f32/997.0; let y=(((i*283+47)%991) as f32/991.0+seconds*0.0005).fract(); let pos=screen.min+egui::vec2(x*screen.width(),y*screen.height()); p.rect_filled(egui::Rect::from_min_size(pos,egui::vec2(2.0,2.0)),0.0,if (seconds*1.1+i as f32).sin()>0.7 { LIGHT } else { LAV }); }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(Color32::TRANSPARENT).inner_margin(20)).show(ctx,|ui| {
            let frame=egui::Frame::NONE.fill(Color32::from_rgba_premultiplied(5,4,10,235)).inner_margin(20).show(ui,|ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| { ui.add(egui::Image::new(&self.logo).fit_to_exact_size(egui::vec2(72.0,72.0))); ui.vertical(|ui| { ui.label(RichText::new("RUNE / SETUP").size(25.0).color(WHITE)); ui.label(RichText::new(self.language.t("Tu asistente local, listo para despegar","Your local assistant is ready for launch")).color(DIM)); }); });
                ui.add_space(5.0);
                ui.horizontal(|ui| { ui.label(self.language.t("Idioma:","Language:")); language_selector(ui, &mut self.language); });
                let l=self.language;
                ui.add_space(6.0); ui.separator(); ui.add_space(8.0);
                ui.label(RichText::new(match self.step { Step::Configure=>l.t("01  Configuración","01  Configuration"),Step::Installing=>l.t("02  Instalando","02  Installing"),Step::Complete=>l.t("03  Completado","03  Complete") }).size(21.0).color(LIGHT)); ui.add_space(8.0);
                ui.horizontal_top(|ui| { let idx=(self.start.elapsed().as_millis()/600) as usize%self.cat.len(); ui.add(egui::Image::new(&self.cat[idx]).fit_to_exact_size(egui::vec2(138.0,138.0))); ui.add_space(10.0); ui.vertical(|ui| {
                    ui.set_min_width((ui.available_width()-4.0).max(100.0));
                    match self.step {
                        Step::Configure=>{ ui.label(l.t("Carpeta de instalación","Installation folder")); ui.add_space(4.0); ui.add_sized([ui.available_width(),32.0],egui::TextEdit::singleline(&mut self.directory).hint_text(l.t("Elige una carpeta","Choose a folder"))); ui.add_space(6.0); if button(ui,l.t("[ Cambiar carpeta ]","[ Browse folder ]"),180.0,!self.selecting).clicked()&&!self.selecting { self.choose_folder(); } ui.add_space(6.0); ui.checkbox(&mut self.desktop,l.t("Crear acceso directo en el Escritorio","Create desktop shortcut")); ui.label(RichText::new(l.t("También se creará un acceso en Menú Inicio.","A Start menu shortcut will also be created.")).color(DIM)); ui.label(RichText::new(l.t("El modelo se obtiene por separado al abrir RUNE.","The model is obtained separately when you open RUNE.")).color(DIM)); },
                        Step::Installing=>{ ui.label(self.phase.text(l)); ui.add_space(12.0); let (r,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),20.0),egui::Sense::hover()); pixel_frame(ui.painter(),r,Color32::from_rgb(20,15,29)); let inner=r.shrink(4.0); let width=inner.width()*self.progress.clamp(0.0,1.0); if width>0.0 { ui.painter().rect_filled(egui::Rect::from_min_size(inner.min,egui::vec2(width,inner.height())),0.0,LAV); } ui.add_space(8.0); ui.label(l.t("No cierres esta ventana durante la instalación.","Do not close this window during installation.")); },
                        Step::Complete=>{ui.label(l.t("RUNE se instaló correctamente.","RUNE was installed successfully.")); if let Some(p)=&self.installed {ui.label(RichText::new(p.display().to_string()).color(DIM));} ui.add_space(12.0); if button(ui,l.t("[ LANZAR RUNE ]","[ LAUNCH RUNE ]"),180.0,true).clicked() { if let Some(root)=&self.installed { if let Err(e)=Command::new(root.join("rune.exe")).current_dir(root).spawn() {self.error=Some(e.to_string());} } } },
                    }
                }); });
                if let Some(error)=&self.error { ui.add_space(8.0); let text=if error=="PATH_NOT_ABSOLUTE" { l.t("Elige una ruta absoluta.","Choose an absolute path.").to_owned() } else { format!("{}: {}",l.t("No se pudo completar la operación","The operation could not be completed"),error) }; ui.colored_label(Color32::from_rgb(255,153,166),text); }
                ui.add_space(10.0); if self.step==Step::Configure && button(ui,l.t("[ INSTALAR ]","[ INSTALL ]"),155.0,!self.selecting).clicked()&&!self.selecting {self.start_install();}
            }); pixel_frame(ui.painter(),frame.response.rect,Color32::TRANSPARENT);
        });
    }
}
// Script constante y rutas como variables de entorno, nunca interpoladas en código.
fn powershell(script:&str,env:&[(&str,&std::ffi::OsStr)])->Result<std::process::Output,String> {
    let system_root=std::env::var_os("SystemRoot").ok_or("SystemRoot unavailable")?;
    let exe=PathBuf::from(system_root).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    let mut cmd=Command::new(exe); cmd.args(["-NoProfile","-NonInteractive","-STA","-Command",script]); for (name,value) in env {cmd.env(name,value);}
    #[cfg(windows)] { use std::os::windows::process::CommandExt; cmd.creation_flags(0x08000000); }
    let output=cmd.output().map_err(|e|e.to_string())?; if !output.status.success() {return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());} Ok(output)
}
fn choose_folder(l:Language)->Result<Option<PathBuf>,String> {
    let description=l.t("Selecciona la carpeta de instalación de RUNE","Select RUNE's installation folder");
    let output=powershell("$ErrorActionPreference='Stop'; [Console]::OutputEncoding=New-Object System.Text.UTF8Encoding $false; Add-Type -AssemblyName System.Windows.Forms; $d=New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description=$env:RUNE_DESCRIPTION; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::Write($d.SelectedPath) }; $d.Dispose()",&[("RUNE_DESCRIPTION",std::ffi::OsStr::new(description))])?;
    let value=String::from_utf8(output.stdout).map_err(|e|e.to_string())?; if value.is_empty(){Ok(None)}else{Ok(Some(PathBuf::from(value)))}
}
fn known_folder(name:&str)->Result<PathBuf,String> {
    let out=powershell("$ErrorActionPreference='Stop'; [Console]::OutputEncoding=New-Object System.Text.UTF8Encoding $false; $p=[Environment]::GetFolderPath($env:RUNE_FOLDER_KIND); if ([string]::IsNullOrWhiteSpace($p)) { throw 'Special folder unavailable' }; [Console]::Write($p)",&[("RUNE_FOLDER_KIND",std::ffi::OsStr::new(name))])?;
    let path=String::from_utf8(out.stdout).map_err(|e|e.to_string())?; if path.is_empty(){Err(format!("Special folder unavailable: {name}"))}else{Ok(PathBuf::from(path))}
}
fn shortcut(destination:&Path,root:&Path)->Result<(),String> {
    let dir=destination.parent().ok_or("Shortcut has no parent")?;
    fs::create_dir_all(dir).map_err(|e|format!("{}: {e}",dir.display()))?;
    // Publicar con hard_link falla si el destino existe y no reemplaza ningún acceso previo.
    let stamp=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let tmp=dir.join(format!(".rune-setup-{}-{stamp}.lnk",std::process::id()));
    OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e|e.to_string())?;
    let target=root.join("rune.exe");
    let result=(|| { powershell("$ErrorActionPreference='Stop'; $s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:RUNE_LINK); $s.TargetPath=$env:RUNE_TARGET; $s.WorkingDirectory=$env:RUNE_ROOT; $s.IconLocation=$env:RUNE_TARGET+',0'; $s.Description='RUNE'; $s.Save()",&[("RUNE_LINK",tmp.as_os_str()),("RUNE_TARGET",target.as_os_str()),("RUNE_ROOT",root.as_os_str())])?; fs::hard_link(&tmp,destination).map_err(|e|format!("{}: {e}",destination.display()))?; Ok(()) })();
    let _=fs::remove_file(&tmp); result
}
fn progress(tx:&Sender<Message>,amount:f32,phase:Phase){let _=tx.send(Message::Progress(amount,phase));}
fn install(root:&Path,desktop:bool,tx:&Sender<Message>)->Result<PathBuf,String> {
    let exe=root.join("rune.exe"); let menu=known_folder("Programs")?.join("RUNE.lnk"); let desktop_link=if desktop {Some(known_folder("Desktop")?.join("RUNE.lnk"))}else{None};
    for path in std::iter::once(&exe).chain(std::iter::once(&menu)).chain(desktop_link.iter()) {if path.exists(){return Err(format!("File already exists (not overwritten): {}",path.display()));}}
    progress(tx,0.02,Phase::Prepare); for folder in ["","models","data","logs","workspace"] {fs::create_dir_all(root.join(folder)).map_err(|e|format!("{}: {e}",root.join(folder).display()))?;}
    let mut file=OpenOptions::new().write(true).create_new(true).open(&exe).map_err(|e|format!("{}: {e}",exe.display()))?; let mut copied=0usize;
    let result=(|| {for chunk in RUNE_EXE.chunks(256*1024) {file.write_all(chunk)?;copied+=chunk.len();progress(tx,0.05+0.75*copied as f32/RUNE_EXE.len() as f32,Phase::Copy);} file.flush()?; Ok::<(),std::io::Error>(())})();
    drop(file); if let Err(e)=result {let _=fs::remove_file(&exe);return Err(e.to_string());}
    progress(tx,0.83,Phase::Menu); shortcut(&menu,root).map_err(|e|format!("{e}; installed executable remains: {}",exe.display()))?;
    if let Some(link)=desktop_link {progress(tx,0.92,Phase::Desktop);shortcut(&link,root).map_err(|e|format!("{e}; executable and Start menu shortcut already created"))?;}
    progress(tx,1.0,Phase::Done); Ok(root.to_path_buf())
}
fn main()->eframe::Result<()> {
    let icon=image::load_from_memory(include_bytes!("../../assets/rune.ico")).ok().map(|i|{let i=i.to_rgba8();egui::IconData{width:i.width(),height:i.height(),rgba:i.into_raw()}});
    let mut viewport=egui::ViewportBuilder::default().with_inner_size([760.0,540.0]).with_min_inner_size([620.0,470.0]); if let Some(icon)=icon {viewport=viewport.with_icon(icon);}
    eframe::run_native("RUNE Setup",eframe::NativeOptions{viewport,..Default::default()},Box::new(|cc|Ok(Box::new(Installer::new(cc)))))
}
