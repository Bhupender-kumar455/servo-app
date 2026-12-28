//! A small test: Servo, a complete web engine written in Rust, inside an egui window.
//!
//! Servo paints into a texture in egui's own OpenGL context, and egui shows that texture like any
//! other picture. So nothing is copied, and egui can draw on top of the page.

// Don't open a console next to the program.
#![windows_subsystem = "windows"]

use std::{
    cell::{Cell, RefCell},
    env,
    error::Error,
    ffi::CString,
    fs, mem,
    net::Ipv4Addr,
    rc::Rc,
    sync::Arc,
};

use dpi::PhysicalSize;
use eframe::{
    CreationContext,
    egui::{
        self, Button, CentralPanel, Color32, Context, CursorIcon, Event, EventFilter, Frame,
        MouseWheelUnit, Panel, PointerButton, Pos2, Rect, Sense, TextEdit, TextureId, Ui,
        ViewportCommand, emath::GuiRounding, pos2, text::CCursorRange, text_edit::TextEditState,
    },
    glow::{self, HasContext, PixelUnpackData},
};
use euclid::Scale;
use gleam::gl::{Gl, GlFns, GlesFns};
use servo::{
    ClipboardAction, Code, CreateNewWebViewRequest, Cursor, DeviceIntRect, DevicePoint,
    EventLoopWaker, InputEvent, Key, KeyState, KeyboardEvent, LoadStatus, Location, Modifiers,
    MouseButton, MouseButtonAction, MouseButtonEvent, MouseMoveEvent, NamedKey, Opts, PrefValue,
    Preferences, RenderingContext, RgbaImage, Servo, ServoBuilder, WebView, WebViewBuilder,
    WebViewDelegate, WheelDelta, WheelEvent, WheelMode,
};
use url::Url;

const START: &str = "https://www.google.com/";

/// Things that sites like Google and Reddit need, but that Servo leaves off because they are not
/// finished. These are the ones its own browser has an option for, without WebGL and WebGPU.
const EXPERIMENTAL: [&str; 19] = [
    "dom_async_clipboard_enabled",
    "dom_entries_api_enabled",
    "dom_exec_command_enabled",
    "dom_fontface_enabled",
    "dom_indexeddb_enabled",
    "dom_intersection_observer_enabled",
    "dom_navigator_protocol_handlers_enabled",
    "dom_notification_enabled",
    "dom_offscreen_canvas_enabled",
    "dom_permissions_enabled",
    "dom_sanitizer_enabled",
    "dom_storage_manager_api_enabled",
    "layout_css_aspect_ratio_enabled",
    "layout_css_backdrop_filter_enabled",
    "layout_css_columns_enabled",
    "layout_css_container_queries_enabled",
    "layout_css_ellipse_corners_enabled",
    "layout_css_font_variations_enabled",
    "layout_css_writing_mode_enabled",
];

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 800.0]),
        ..Default::default()
    };
    let create = |cc: &CreationContext| Ok(Box::new(App::new(cc)?) as Box<dyn eframe::App>);
    eframe::run_native("Servo test", options, Box::new(create))
}

struct App {
    view: WebView,
    news: Rc<News>,
    surface: Rc<Surface>,
    /// How egui calls the surface's texture. There is none before the first frame.
    texture: Option<TextureId>,
    /// What the address bar says.
    address: String,
    /// The page's address when the bar last took it over.
    url: Option<Url>,
    title: Option<String>,
    /// Whether the page gets the keyboard the next time it is drawn.
    focus_page: bool,
    /// Where the mouse was last.
    pointer: Pos2,
    servo: Servo,
}

impl App {
    fn new(cc: &CreationContext) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let surface = Rc::new(Surface::new(cc)?);

        // Cookies and whatever else sites store stay next to the program.
        let data = env::current_exe()?.with_file_name("data");
        fs::create_dir_all(&data)?;
        let options = Opts {
            config_dir: Some(data),
            // One broken page must not take the whole program down.
            hard_fail: false,
            ..Default::default()
        };
        let mut preferences = Preferences::default();
        for name in EXPERIMENTAL {
            preferences.set_value(name, PrefValue::Bool(true));
        }
        let servo = ServoBuilder::default()
            .opts(options)
            .preferences(preferences)
            .event_loop_waker(Box::new(Waker(cc.egui_ctx.clone())))
            .build();
        servo.setup_logging();

        let typed = env::args().nth(1);
        let url = typed.and_then(|typed| find(&typed));
        let news = Rc::new(News::default());
        let view = WebViewBuilder::new(&servo, surface.clone())
            .url(url.unwrap_or_else(|| Url::parse(START).expect("a valid address")))
            .delegate(news.clone())
            .build();
        Ok(Self {
            view,
            news,
            surface,
            texture: None,
            address: String::new(),
            url: None,
            title: None,
            focus_page: true,
            pointer: Pos2::ZERO,
            servo,
        })
    }

    fn bar(&mut self, ui: &mut Ui) {
        let back = Button::new("Back");
        if ui.add_enabled(self.view.can_go_back(), back).clicked() {
            self.view.go_back(1);
        }
        let forward = Button::new("Forward");
        if ui
            .add_enabled(self.view.can_go_forward(), forward)
            .clicked()
        {
            self.view.go_forward(1);
        }
        if ui.button("Reload").clicked() {
            self.view.reload();
        }
        if !matches!(
            self.view.load_status(),
            LoadStatus::Complete | LoadStatus::Stopped
        ) {
            ui.spinner();
        }
        // Without a name of its own it would lose the keyboard when the spinner comes or goes.
        let text = TextEdit::singleline(&mut self.address)
            .id_salt("address")
            .hint_text("Address or search")
            .desired_width(f32::INFINITY);
        let text = ui.add(text);
        // As in other browsers, so that typing replaces the old address.
        if text.gained_focus() {
            let mut state = TextEditState::load(ui.ctx(), text.id).unwrap_or_default();
            let all = CCursorRange::select_all_str(&self.address);
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), text.id);
        }
        if text.lost_focus()
            && ui.input(|input| input.key_pressed(egui::Key::Enter))
            && let Some(url) = find(self.address.trim())
        {
            self.view.load(url);
            self.focus_page = true;
        }
        // Not while something is being typed. `text.has_focus()` would be false as soon as another
        // window is in front.
        let typing = ui.memory(|memory| memory.has_focus(text.id));
        let url = self.view.url();
        if url != self.url && !typing {
            self.address = url.as_ref().map_or_else(String::new, Url::to_string);
            self.url = url;
        }
    }

    fn page(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let scale = ui.pixels_per_point();
        let (rect, page) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        // One pixel of the page for one pixel of the screen, or text gets blurry.
        let rect = rect.round_to_pixels(scale);
        let size = (rect.size() * scale).round();
        let size = PhysicalSize::new(size.x as u32, size.y as u32);
        self.view.set_hidpi_scale_factor(Scale::new(scale));
        if size.width > 0 && size.height > 0 && size != self.surface.size() {
            self.view.resize(size);
            // A resized texture is empty, and the page's next frame takes a moment.
            self.view.paint();
            self.surface.leave();
        }
        let texture = *self
            .texture
            .get_or_insert_with(|| frame.register_native_glow_texture(self.surface.texture));
        // For OpenGL, a picture starts at the bottom.
        let upside_down = Rect::from_min_max(pos2(0.0, 1.0), pos2(1.0, 0.0));
        ui.painter()
            .image(texture, rect, upside_down, Color32::WHITE);

        // These keys would move the focus to the buttons above.
        let keys = EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        };
        // Not `page.has_focus()` here either, or the page would never hear that the keys were let
        // go.
        let focused = ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(page.id, keys);
            memory.has_focus(page.id)
        });
        // Only from the next frame on, or the Enter that ends an address would reach the page too.
        // A tap on a touchpad can begin and end within one frame, and is only a click then.
        let pressed = page.is_pointer_button_down_on() || page.clicked();
        if mem::take(&mut self.focus_page) || pressed {
            page.request_focus();
        }
        // Copied out first: Servo may ask for a new frame at once, and egui would wait forever for
        // the lock that `input` holds.
        let events = ui.input(|input| input.events.clone());
        for event in events {
            if let Event::PointerMoved(pos) = event {
                self.pointer = pos;
            }
            for event in translate(event, rect, scale, self.pointer, focused) {
                self.view.notify_input_event(event);
            }
        }
        if page.contains_pointer() {
            ui.ctx().set_cursor_icon(match self.view.cursor() {
                Cursor::Pointer => CursorIcon::PointingHand,
                Cursor::Text => CursorIcon::Text,
                _ => CursorIcon::Default,
            });
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.servo.spin_event_loop();
        if let Some(view) = self.news.view.take() {
            self.view = view;
        }
        if self.news.frame.take() {
            self.view.paint();
        }
        if self.view.animating() {
            ctx.request_repaint();
        }
        self.surface.leave();

        let title = self.view.page_title();
        if title != self.title {
            let title_bar = title.as_deref().unwrap_or("Servo test").to_owned();
            ctx.send_viewport_cmd(ViewportCommand::Title(title_bar));
            self.title = title;
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        Panel::top("bar").show(ui, |ui| ui.horizontal(|ui| self.bar(ui)));
        CentralPanel::default()
            .frame(Frame::NONE)
            .show(ui, |ui| self.page(ui, frame));
    }
}

/// What Servo reported since the last frame.
#[derive(Default)]
struct News {
    /// The page looks different now.
    frame: Cell<bool>,
    /// The page opened another one.
    view: RefCell<Option<WebView>>,
}

impl WebViewDelegate for News {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.frame.set(true);
    }

    // shortcut: a link that wants a new tab replaces the page for good, until there are tabs.
    fn request_create_new(&self, page: WebView, request: CreateNewWebViewRequest) {
        let view = request
            .builder(page.rendering_context())
            .delegate(page.delegate())
            .build();
        self.view.replace(Some(view));
    }
}

/// Servo works on other threads, and calls this when there is something to do on ours.
#[derive(Clone)]
struct Waker(Context);

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        self.0.request_repaint();
    }
}

/// What Servo paints into: a texture in egui's OpenGL context. That context is the only one on this
/// thread, and stays selected all the time, which is what makes the `unsafe` calls here fine.
struct Surface {
    gl: Arc<glow::Context>,
    /// The same functions once more, for Servo.
    gleam: Rc<dyn Gl>,
    framebuffer: glow::Framebuffer,
    texture: glow::Texture,
    depth: glow::Renderbuffer,
    size: Cell<PhysicalSize<u32>>,
}

impl Surface {
    fn new(cc: &CreationContext) -> Result<Self, String> {
        let gl = cc.gl.clone().ok_or("OpenGL is missing")?;
        let find = cc.get_proc_address.clone().ok_or("OpenGL is missing")?;
        let find = |name: &str| find(&CString::new(name).expect("a name without a zero"));
        let surface = unsafe {
            Self {
                gleam: match gl.version().is_embedded {
                    true => GlesFns::load_with(find),
                    false => GlFns::load_with(find),
                },
                framebuffer: gl.create_framebuffer()?,
                texture: gl.create_texture()?,
                depth: gl.create_renderbuffer()?,
                size: Cell::default(),
                gl,
            }
        };
        // The first frame brings the real size, but there is no such thing as an empty texture.
        surface.resize(PhysicalSize::new(1, 1));
        let gl = &surface.gl;
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(surface.texture));
            for (name, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
                (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            surface.prepare_for_rendering();
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(surface.texture),
                0,
            );
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(surface.depth),
            );
        }
        surface.leave();
        Ok(surface)
    }

    /// Servo leaves its own target selected, but egui wants to draw into the window.
    fn leave(&self) {
        unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, None) };
    }
}

impl RenderingContext for Surface {
    fn prepare_for_rendering(&self) {
        let framebuffer = Some(self.framebuffer);
        unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, framebuffer) };
    }

    fn resize(&self, size: PhysicalSize<u32>) {
        self.size.set(size);
        let (width, height) = (size.width as i32, size.height as i32);
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            self.gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                width,
                height,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                PixelUnpackData::Slice(None),
            );
            self.gl.bind_texture(glow::TEXTURE_2D, None);
            self.gl
                .bind_renderbuffer(glow::RENDERBUFFER, Some(self.depth));
            self.gl.renderbuffer_storage(
                glow::RENDERBUFFER,
                glow::DEPTH_COMPONENT24,
                width,
                height,
            );
        }
    }

    fn size(&self) -> PhysicalSize<u32> {
        self.size.get()
    }

    /// Only for Servo's screenshots, and nothing here takes any.
    fn read_to_image(&self, _: DeviceIntRect) -> Option<RgbaImage> {
        None
    }

    /// Nothing to do, egui shows the texture.
    fn present(&self) {}

    fn make_current(&self) -> Result<(), surfman::Error> {
        Ok(())
    }

    fn gleam_gl_api(&self) -> Rc<dyn Gl> {
        self.gleam.clone()
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        self.gl.clone()
    }
}

/// What something that happened in the window means for the page, which is at `rect` and has the
/// keyboard if it is `focused`.
fn translate(
    event: Event,
    rect: Rect,
    scale: f32,
    pointer: Pos2,
    focused: bool,
) -> Vec<InputEvent> {
    let point = |pos: Pos2| {
        let pos = (pos - rect.min) * scale;
        DevicePoint::new(pos.x, pos.y).into()
    };
    let key = |state, key, modifiers, repeat| {
        InputEvent::Keyboard(KeyboardEvent::new_without_event(
            state,
            key,
            Code::Unidentified,
            Location::Standard,
            modifiers,
            repeat,
            false,
        ))
    };
    match event {
        Event::PointerMoved(pos) if rect.contains(pos) => {
            vec![InputEvent::MouseMove(MouseMoveEvent::new(point(pos)))]
        }
        Event::PointerMoved(_) | Event::PointerGone => {
            vec![InputEvent::MouseLeftViewport(Default::default())]
        }
        Event::PointerButton {
            pos,
            button,
            pressed,
            ..
        } if rect.contains(pos) => {
            let action = match pressed {
                true => MouseButtonAction::Down,
                false => MouseButtonAction::Up,
            };
            let button = match button {
                PointerButton::Primary => MouseButton::Primary,
                PointerButton::Secondary => MouseButton::Secondary,
                PointerButton::Middle => MouseButton::Auxiliary,
                PointerButton::Extra1 => MouseButton::Back,
                PointerButton::Extra2 => MouseButton::Forward,
            };
            let event = MouseButtonEvent::new(action, button, point(pos));
            vec![InputEvent::MouseButton(event)]
        }
        Event::MouseWheel {
            unit,
            delta,
            modifiers: held,
            ..
        } if rect.contains(pointer) => {
            let step = match unit {
                MouseWheelUnit::Point => scale,
                // As far as in Servo's own browser.
                MouseWheelUnit::Line => 76.0,
                MouseWheelUnit::Page => rect.height() * scale,
            };
            let delta = WheelDelta {
                x: f64::from(delta.x * step),
                y: f64::from(delta.y * step),
                z: 0.0,
                mode: WheelMode::DeltaPixel,
            };
            let event = WheelEvent::new(delta, point(pointer), modifiers(held));
            vec![InputEvent::Wheel(event)]
        }
        _ if !focused => Vec::new(),
        Event::Copy => vec![InputEvent::EditingAction(ClipboardAction::Copy)],
        Event::Cut => vec![InputEvent::EditingAction(ClipboardAction::Cut)],
        // Servo reads the clipboard itself.
        Event::Paste(_) => vec![InputEvent::EditingAction(ClipboardAction::Paste)],
        Event::Text(text) => [KeyState::Down, KeyState::Up]
            .map(|state| {
                let text = Key::Character(text.clone());
                key(state, text, Modifiers::empty(), false)
            })
            .into(),
        Event::Key {
            key: which,
            pressed,
            repeat,
            modifiers: held,
            ..
        } => {
            let state = match pressed {
                true => KeyState::Down,
                false => KeyState::Up,
            };
            let name = match which {
                egui::Key::ArrowDown => Key::Named(NamedKey::ArrowDown),
                egui::Key::ArrowLeft => Key::Named(NamedKey::ArrowLeft),
                egui::Key::ArrowRight => Key::Named(NamedKey::ArrowRight),
                egui::Key::ArrowUp => Key::Named(NamedKey::ArrowUp),
                egui::Key::Backspace => Key::Named(NamedKey::Backspace),
                egui::Key::Delete => Key::Named(NamedKey::Delete),
                egui::Key::End => Key::Named(NamedKey::End),
                egui::Key::Enter => Key::Named(NamedKey::Enter),
                egui::Key::Escape => Key::Named(NamedKey::Escape),
                egui::Key::Home => Key::Named(NamedKey::Home),
                egui::Key::PageDown => Key::Named(NamedKey::PageDown),
                egui::Key::PageUp => Key::Named(NamedKey::PageUp),
                egui::Key::Tab => Key::Named(NamedKey::Tab),
                // Everything else comes as text, except for shortcuts like Ctrl+A.
                other if held.ctrl && !held.alt => Key::Character(other.name().to_lowercase()),
                _ => return Vec::new(),
            };
            vec![key(state, name, modifiers(held), repeat)]
        }
        _ => Vec::new(),
    }
}

fn modifiers(held: egui::Modifiers) -> Modifiers {
    let mut modifiers = Modifiers::empty();
    modifiers.set(Modifiers::ALT, held.alt);
    modifiers.set(Modifiers::CONTROL, held.ctrl);
    modifiers.set(Modifiers::SHIFT, held.shift);
    modifiers
}

/// Where to go for something typed into the address bar. Words are looked up on the web. There is no
/// answer to addresses that aren't on the web, like those of files.
fn find(typed: &str) -> Option<Url> {
    let web = |text: &str| {
        let url = Url::parse(text).ok();
        url.filter(|url| matches!(url.scheme(), "http" | "https" | "about"))
    };
    if let Some(url) = web(typed) {
        return Some(url);
    }
    if typed.is_empty() || typed.contains("://") || typed.contains(":\\") {
        return None;
    }
    let host = typed.split(['/', ':', '?', '#']).next().unwrap_or("");
    // Programs and devices of one's own rarely do https.
    let own = host == "localhost" || host.parse::<Ipv4Addr>().is_ok();
    let words = typed.contains(char::is_whitespace) || !typed.contains(['.', ':', '/']);
    if words && !own {
        return Url::parse_with_params("https://www.google.com/search", [("q", typed)]).ok();
    }
    let scheme = if own { "http" } else { "https" };
    // Without this, `mailto:me@example.com` would log in to example.com.
    web(&format!("{scheme}://{typed}")).filter(|url| url.username().is_empty())
}

#[cfg(test)]
mod tests {
    use eframe::egui::{MouseWheelSource, TouchPhase, vec2};

    use super::*;

    #[test]
    fn typed_text_leads_somewhere_sensible() {
        for (typed, url) in [
            ("example.com", "https://example.com/"),
            ("http://example.com/a?b", "http://example.com/a?b"),
            ("localhost:8199/x", "http://localhost:8199/x"),
            ("rust", "https://www.google.com/search?q=rust"),
            ("is 1 > 2?", "https://www.google.com/search?q=is+1+%3E+2%3F"),
            // Not on the web, and nobody else's business either.
            ("C:\\My Files\\a.txt", ""),
            ("mailto:me@example.com", ""),
            ("", ""),
        ] {
            let found = find(typed).map_or(String::new(), String::from);
            assert_eq!(found, url, "{typed}");
        }
    }

    #[test]
    fn events_reach_the_right_place_of_the_page() {
        // The page is below the address bar, on a screen with 150% zoom.
        let rect = Rect::from_min_max(pos2(0.0, 40.0), pos2(200.0, 140.0));
        let send = |event, focused| {
            let pointer = pos2(10.0, 50.0);
            format!("{:?}", translate(event, rect, 1.5, pointer, focused))
        };

        let press = |y| Event::PointerButton {
            pos: pos2(10.0, y),
            button: PointerButton::Middle,
            pressed: true,
            modifiers: Default::default(),
        };
        let press_on_page = send(press(50.0), false);
        assert!(press_on_page.contains("Auxiliary"), "{press_on_page}");
        assert!(press_on_page.contains("(15.0, 15.0)"), "{press_on_page}");
        assert_eq!(send(press(20.0), true), "[]");

        let wheel = send(
            Event::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta: vec2(0.0, -1.0),
                phase: TouchPhase::Move,
                source: MouseWheelSource::Unknown,
                modifiers: Default::default(),
            },
            false,
        );
        assert!(wheel.contains("y: -76.0"), "{wheel}");
        assert!(wheel.contains("(15.0, 15.0)"), "{wheel}");

        let text = send(Event::Text("ü".to_owned()), true);
        assert_eq!(text.matches("Character(\"ü\")").count(), 2, "{text}");
        assert_eq!(send(Event::Text("ü".to_owned()), false), "[]");

        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let select_all = send(key(egui::Key::A, egui::Modifiers::CTRL), true);
        assert!(select_all.contains("Character(\"a\")"), "{select_all}");
        // This one comes as text too, and must not be typed twice.
        assert_eq!(send(key(egui::Key::A, egui::Modifiers::NONE), true), "[]");
    }
}
