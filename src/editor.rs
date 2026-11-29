use crate::scope::{self, Trail};
use crate::stereo::Monitor;
use crate::{ScopeParams, Shared, View};
use nice_plug::{context::gui::GuiContext, editor::dpi::LogicalSize, prelude::*};
use egui::{
    self, Align2, Color32, ColorImage, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke,
    TextureHandle, TextureOptions, Vec2,
};
use nice_plug_egui::{
    create_egui_editor, resizable_window::ResizableWindow, EguiEditor, EguiEditorState,
    EguiNiceSettings, NiceEguiApp, RepaintNotifier,
};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
use std::sync::atomic::Ordering;
use std::sync::Arc;

const BACKGROUND: Color32 = Color32::from_rgb(18, 22, 28);
const PANEL: Color32 = Color32::from_rgb(27, 34, 43);
const GRAPH: Color32 = Color32::from_rgb(13, 17, 23);
const GRID: Color32 = Color32::from_rgb(44, 53, 66);
const LABEL: Color32 = Color32::from_rgb(130, 142, 158);
const TEXT: Color32 = Color32::from_gray(220);
const ACCENT: Color32 = Color32::from_rgb(72, 176, 235);
const CLIP: Color32 = Color32::from_rgb(255, 90, 80);
const METER: Color32 = Color32::from_rgb(90, 200, 120);
const WARN: Color32 = Color32::from_rgb(255, 196, 70);

/// The scope's resolution, in cells per side.
const TRAIL_SIZE: usize = 360;
/// How bright one sample makes the cells it crosses, before tone mapping, at 800 samples a
/// frame (48 kHz at 60 frames a second). Scaled by the samples per frame, so the picture looks
/// the same at any sample rate or frame rate.
const SAMPLE_BRIGHTNESS: f32 = 0.25;
const NOMINAL_SAMPLES_PER_FRAME: f32 = 800.0;
/// The polar view draws single points rather than lines, so each needs to be brighter.
const POINT_BOOST: f32 = 4.0;
/// How fast the level meters fall, in dB per second.
const METER_FALL_DB: f32 = 24.0;
/// The bottom of the level meters.
const METER_FLOOR_DB: f32 = -60.0;
const METERS_WIDTH: f32 = 300.0;
/// How long auto-zoom remembers a peak before zooming back in, in seconds.
const ZOOM_MEMORY: f32 = 1.5;

/// What the display remembers between frames.
struct State {
    trail: Trail,
    image: ColorImage,
    texture: Option<TextureHandle>,
    /// How many ring pairs the editor has read.
    cursor: usize,
    /// The last point drawn, so the next sample connects to it.
    last: Option<(f32, f32)>,
    view: View,
    paused: bool,

    /// The zoom in use, in dB, and the largest coordinate seen lately, for auto-zoom.
    zoom_db: f32,
    recent_peak: f32,

    /// L, R, M and S in dB, falling at `METER_FALL_DB`.
    meters_db: [f32; 4],
    max_db: [f32; 4],
    correlation: f32,
    width: f32,
    balance_db: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            trail: Trail::new(TRAIL_SIZE),
            image: ColorImage::filled([TRAIL_SIZE, TRAIL_SIZE], Color32::TRANSPARENT),
            texture: None,
            cursor: 0,
            last: None,
            view: View::Scope,
            paused: false,
            zoom_db: 0.0,
            recent_peak: 0.0,
            meters_db: [METER_FLOOR_DB; 4],
            max_db: [f32::NEG_INFINITY; 4],
            correlation: 1.0,
            width: 0.0,
            balance_db: 0.0,
        }
    }
}

impl State {
    fn clear(&mut self) {
        self.trail.clear();
        self.last = None;
        self.max_db = [f32::NEG_INFINITY; 4];
    }

    /// Fades the trail and draws the samples that arrived since the last frame.
    fn update_scope(&mut self, shared: &Shared, params: &ScopeParams, dt: f32) {
        let view = params.view.value();
        if view != self.view {
            self.view = view;
            self.trail.clear();
            self.last = None;
        }
        if self.paused {
            // Skip what arrives while paused, so resuming shows the present.
            self.cursor = shared.ring.written();
            return;
        }
        self.trail.fade(scope::fade(dt, params.persistence.value() / 1000.0));

        // Auto-zoom follows the peaks up to the last frame, so the ring is read once.
        if params.auto_zoom.value() {
            let target = scope::auto_zoom_db(self.recent_peak);
            // Zoom out at once so nothing leaves the scope, and back in gently.
            self.zoom_db = if target < self.zoom_db {
                target
            } else {
                self.zoom_db + (target - self.zoom_db) * (1.0 - (-dt * 2.0).exp())
            };
        } else {
            self.zoom_db = params.zoom.value();
        }

        let zoom = util::db_to_gain(self.zoom_db);
        let pending = shared
            .ring
            .written()
            .wrapping_sub(self.cursor)
            .min(shared.ring.capacity() / 2);
        let each = SAMPLE_BRIGHTNESS * NOMINAL_SAMPLES_PER_FRAME / pending.max(1) as f32;
        let trail = &mut self.trail;
        let mut last = self.last;
        let mut peak = 0.0f32;
        let cursor = shared.ring.read_since(self.cursor, |l, r| {
            let (x, y) = scope::lissajous(l, r);
            peak = peak.max(x.abs()).max(y.abs());
            let (x, y) = match view {
                View::Scope => scope::lissajous(l, r),
                View::Polar => scope::polar(l, r),
            };
            let point = (x * zoom, y * zoom);
            match (view, last) {
                // Folding makes a sample's neighbour jump to the other side, so the polar view
                // draws points, not lines.
                (View::Scope, Some(from)) => trail.line(from, point, each),
                _ => trail.splat(point.0, point.1, each * POINT_BOOST),
            }
            last = Some(point);
        });
        self.last = last;
        self.cursor = cursor;
        self.recent_peak = peak.max(self.recent_peak * scope::fade(dt, ZOOM_MEMORY));

        for (pixel, &cell) in self.image.pixels.iter_mut().zip(self.trail.cells()) {
            *pixel = glow(1.0 - (-cell * 0.35).exp());
        }
    }

    fn update_meters(&mut self, shared: &Shared, dt: f32) {
        for i in 0..4 {
            let gain = shared.peaks[i].swap(0.0, Ordering::Relaxed);
            let db = util::gain_to_db(gain).max(METER_FLOOR_DB);
            if !self.paused {
                self.meters_db[i] = db.max(self.meters_db[i] - METER_FALL_DB * dt);
                if gain > 0.0 {
                    self.max_db[i] = self.max_db[i].max(util::gain_to_db(gain));
                }
            }
        }
        if self.paused {
            return;
        }
        let smooth = 1.0 - (-dt * 8.0).exp();
        let follow = |value: &mut f32, target: f32| *value += (target - *value) * smooth;
        follow(&mut self.correlation, shared.correlation.load(Ordering::Relaxed));
        follow(&mut self.width, shared.width.load(Ordering::Relaxed).min(4.0));
        follow(&mut self.balance_db, shared.balance_db.load(Ordering::Relaxed));
    }
}

/// From transparent through the accent to white, for the trail's brightness from 0 to 1.
fn glow(t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.6 {
        let a = t / 0.6;
        let c = ACCENT;
        Color32::from_rgba_premultiplied(
            (c.r() as f32 * a) as u8,
            (c.g() as f32 * a) as u8,
            (c.b() as f32 * a) as u8,
            (255.0 * a) as u8,
        )
    } else {
        let a = (t - 0.6) / 0.4;
        let mix = |c: u8| (c as f32 + (255.0 - c as f32) * a) as u8;
        Color32::from_rgb(mix(ACCENT.r()), mix(ACCENT.g()), mix(ACCENT.b()))
    }
}

const WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(900.0, 560.0);
const MIN_SIZE: LogicalSize<f32> = LogicalSize::new(760.0, 480.0);

pub type Editor = EguiEditor<ScopeEditor>;

pub fn default_state() -> Arc<EguiEditorState> {
    EguiEditorState::from_size(WINDOW_SIZE, 1.0)
}

pub fn create(
    editor_state: Arc<EguiEditorState>,
    params: Arc<ScopeParams>,
    shared: Arc<Shared>,
) -> Option<Editor> {
    create_egui_editor(
        editor_state,
        RepaintNotifier::new(),
        EguiNiceSettings::new().with_resize_hint(ResizeHint::resizable().with_min_logical_size(MIN_SIZE)),
        ScopeEditor {
            params,
            shared,
            gui: None,
            state: State::default(),
        },
    )
}

pub struct ScopeEditor {
    params: Arc<ScopeParams>,
    shared: Arc<Shared>,
    /// Only set while the window is open.
    gui: Option<GuiContext>,
    state: State,
}

impl NiceEguiApp for ScopeEditor {
    fn build(
        &mut self,
        ctx: egui::Context,
        gui: GuiContext,
        _frame: &mut nice_plug_egui::Frame,
    ) -> Result<(), nice_plug_egui::baseview::HandlerError> {
        let mut style = (*ctx.global_style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = BACKGROUND;
        style.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.6);
        ctx.set_global_style(style);
        self.gui = Some(gui);
        Ok(())
    }

    fn editor_closed(&mut self) {
        self.gui = None;
        // The texture belongs to the closed window's egui context.
        self.state.texture = None;
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut nice_plug_egui::Frame) {
        let Some(gui) = self.gui.as_ref() else {
            return;
        };
        let setter = &gui.param_setter();
        let (params, shared, state) = (&*self.params, &*self.shared, &mut self.state);

        ui.ctx().request_repaint();
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        state.update_scope(&shared, &params, dt);
        state.update_meters(&shared, dt);

        ResizableWindow::new("resize")
            .min_size(Vec2::new(MIN_SIZE.width, MIN_SIZE.height))
            .show(ui, |ui| {
                egui::Frame::default().inner_margin(10.0).show(ui, |ui| {
                    top_bar(ui, setter, &params, state);
                    ui.add_space(6.0);
                    knobs(ui, setter, &params);
                    ui.add_space(8.0);

                    let full = ui.available_rect_before_wrap();
                    ui.allocate_rect(full, Sense::hover());
                    let meters_rect = Rect::from_min_max(
                        Pos2::new(full.right() - METERS_WIDTH, full.top()),
                        full.max,
                    );
                    let left = Rect::from_min_max(
                        full.min,
                        Pos2::new(meters_rect.left() - 10.0, full.bottom()),
                    );
                    let bars_height = 92.0;
                    let scope_rect = Rect::from_min_max(
                        left.min,
                        Pos2::new(left.right(), left.bottom() - bars_height - 8.0),
                    );
                    let bars_rect = Rect::from_min_max(
                        Pos2::new(left.left(), scope_rect.bottom() + 8.0),
                        left.max,
                    );
                    scope_panel(ui, scope_rect, &params, state);
                    bars(ui, bars_rect, state);
                    meters(ui, meters_rect, state);
                });
            });
    }
}

fn set<P: Param>(setter: &ParamSetter, param: &P, value: P::Plain) {
    setter.begin_set_parameter(param);
    setter.set_parameter(param, value);
    setter.end_set_parameter(param);
}

fn top_bar(ui: &mut egui::Ui, setter: &ParamSetter, params: &ScopeParams, state: &mut State) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("OPEN STEREO SCOPE")
                .size(17.0)
                .strong()
                .color(Color32::from_gray(225)),
        );
        ui.add_space(16.0);

        let view = params.view.value();
        for option in [View::Scope, View::Polar] {
            let name = View::variants()[option.to_index()];
            if ui.selectable_label(view == option, name).clicked() {
                set(setter, &params.view, option);
            }
        }
        ui.separator();
        let auto = params.auto_zoom.value();
        if ui
            .selectable_label(auto, "Auto zoom")
            .on_hover_text("Magnifies quiet signals so they fill the scope")
            .clicked()
        {
            set(setter, &params.auto_zoom, !auto);
        }
        if ui
            .selectable_label(state.paused, if state.paused { "▶ Resume" } else { "⏸ Pause" })
            .clicked()
        {
            state.paused = !state.paused;
        }
        if ui
            .button("⟲ Reset")
            .on_hover_text("Clears the scope and the highest levels")
            .clicked()
        {
            state.clear();
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let monitor = params.monitor.value();
            // Right to left, so add them in reverse.
            for option in [Monitor::Side, Monitor::Mid, Monitor::Right, Monitor::Left, Monitor::Stereo] {
                let name = Monitor::variants()[option.to_index()];
                let selected = monitor == option;
                let text = if selected && option != Monitor::Stereo {
                    RichText::new(name).color(WARN)
                } else {
                    RichText::new(name)
                };
                if ui
                    .selectable_label(selected, text)
                    .on_hover_text("What the plugin plays. The scope always shows the input.")
                    .clicked()
                {
                    set(setter, &params.monitor, option);
                }
            }
            ui.label(RichText::new("Listen").color(LABEL));
        });
    });
}

fn knobs(ui: &mut egui::Ui, setter: &ParamSetter, params: &ScopeParams) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 62.0), Sense::hover());
    ui.painter().rect_filled(rect, 6.0, PANEL);
    let knobs = [
        (&params.persistence, "PERSISTENCE"),
        (&params.zoom, "ZOOM"),
        (&params.output, "OUTPUT"),
    ];
    let cell = rect.width() / knobs.len() as f32;
    for (i, (param, label)) in knobs.into_iter().enumerate() {
        let area = Rect::from_min_size(
            Pos2::new(rect.left() + cell * i as f32 + 10.0, rect.top() + 7.0),
            Vec2::new(cell - 20.0, 48.0),
        );
        let dimmed = std::ptr::eq(param, &params.zoom) && params.auto_zoom.value();
        knob(ui, setter, param, label, area, dimmed);
    }
}

/// A knob with its name and value beside it. Drag up and down to turn it (hold Shift for fine
/// steps), double-click to reset it. A dimmed knob still turns, but isn't in use.
fn knob(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    param: &FloatParam,
    label: &str,
    area: Rect,
    dimmed: bool,
) {
    let knob_rect = Rect::from_min_size(area.min, Vec2::splat(area.height()));
    let id = ui.scope_id().with(label);
    let response = ui.interact(knob_rect, id, Sense::click_and_drag());

    if response.double_clicked() {
        set(setter, param, param.default_plain_value());
    } else if response.drag_started() {
        setter.begin_set_parameter(param);
        let start = param.unmodulated_normalized_value();
        ui.data_mut(|d| d.insert_temp(id, start));
    } else if response.dragged() {
        // Accumulate the drag separately, since the parameter rounds to its step size.
        let fine = ui.input(|i| i.modifiers.shift);
        let delta = -response.drag_delta().y / if fine { 1000.0 } else { 200.0 };
        let normalized = ui.data_mut(|d| {
            let value = d.get_temp_mut_or(id, param.unmodulated_normalized_value());
            *value = (*value + delta).clamp(0.0, 1.0);
            *value
        });
        setter.set_parameter_normalized(param, normalized);
    }
    if response.drag_stopped() {
        setter.end_set_parameter(param);
    }

    let painter = ui.painter();
    let center = knob_rect.center();
    let radius = knob_rect.width() / 2.0 - 3.0;
    let (start, sweep) = (0.75 * PI, 1.5 * PI);
    let arc = |from: f32, to: f32| -> Vec<Pos2> {
        (0..=32)
            .map(|i| {
                let a = start + sweep * (from + (to - from) * i as f32 / 32.0);
                center + Vec2::angled(a) * radius
            })
            .collect()
    };
    let value = param.unmodulated_normalized_value();
    let accent = if dimmed { LABEL.gamma_multiply(0.6) } else { ACCENT };
    painter.add(Shape::line(arc(0.0, 1.0), Stroke::new(4.0_f32, GRID)));
    painter.add(Shape::line(arc(0.0, value), Stroke::new(4.0_f32, accent)));
    let hovered = response.hovered() || response.dragged();
    painter.circle_filled(center, radius - 6.0, Color32::from_gray(if hovered { 70 } else { 55 }));
    let angle = start + sweep * value;
    painter.line_segment(
        [center + Vec2::angled(angle) * (radius - 16.0), center + Vec2::angled(angle) * (radius - 7.0)],
        Stroke::new(3.0_f32, Color32::WHITE),
    );

    let text_x = knob_rect.right() + 10.0;
    painter.text(
        Pos2::new(text_x, area.center().y - 2.0),
        Align2::LEFT_BOTTOM,
        label,
        FontId::proportional(15.0),
        Color32::from_gray(225),
    );
    let value_text = if dimmed { "Auto".to_owned() } else { param.to_string() };
    painter.text(
        Pos2::new(text_x, area.center().y + 2.0),
        Align2::LEFT_TOP,
        value_text,
        FontId::proportional(14.0),
        LABEL,
    );
}

fn scope_panel(ui: &mut egui::Ui, rect: Rect, params: &ScopeParams, state: &mut State) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, PANEL);
    // The scope is square. The polar view only uses the upper half, so it's twice as wide as
    // it's tall, with the origin at the middle of its bottom edge.
    let (side, plot, origin, uv_bottom) = match state.view {
        View::Scope => {
            let side = (rect.width().min(rect.height()) - 24.0).max(10.0);
            let plot = Rect::from_center_size(rect.center(), Vec2::splat(side));
            (side, plot, plot.center(), 1.0)
        }
        View::Polar => {
            let side = (rect.width() - 24.0).min(2.0 * (rect.height() - 48.0)).max(10.0);
            let plot = Rect::from_center_size(rect.center(), Vec2::new(side, side / 2.0));
            (side, plot, plot.center_bottom(), 0.5)
        }
    };
    painter.rect_filled(plot, 4.0, GRAPH);

    // The point at (x, y), each from -1 to 1 with y up.
    let at = |x: f32, y: f32| Pos2::new(origin.x + x * side / 2.0, origin.y - y * side / 2.0);
    let grid = Stroke::new(1.0_f32, GRID);
    let label = |pos: Pos2, align: Align2, text: &str| {
        painter.text(pos, align, text, FontId::proportional(14.0), LABEL);
    };

    match state.view {
        View::Scope => {
            // The axes, and the diamond full scale reaches at 0 dB of zoom.
            painter.line_segment([at(-1.0, 0.0), at(1.0, 0.0)], grid);
            painter.line_segment([at(0.0, -1.0), at(0.0, 1.0)], grid);
            painter.line_segment([at(-0.92, 0.92), at(0.92, -0.92)], grid);
            painter.line_segment([at(-0.92, -0.92), at(0.92, 0.92)], grid);
            let zoom = util::db_to_gain(state.zoom_db);
            let r = (1.0 / zoom).min(1.0);
            let diamond = vec![at(0.0, r), at(r, 0.0), at(0.0, -r), at(-r, 0.0), at(0.0, r)];
            painter.add(Shape::line(diamond, Stroke::new(1.0_f32, GRID.gamma_multiply(1.5))));
            label(at(-0.92, 0.92) + Vec2::new(4.0, 4.0), Align2::LEFT_TOP, "L");
            label(at(0.92, 0.92) + Vec2::new(-4.0, 4.0), Align2::RIGHT_TOP, "R");
            label(at(0.0, 1.0) + Vec2::new(6.0, 4.0), Align2::LEFT_TOP, "M");
            label(at(-1.0, 0.0) + Vec2::new(4.0, -4.0), Align2::LEFT_BOTTOM, "+S");
            label(at(1.0, 0.0) + Vec2::new(-4.0, -4.0), Align2::RIGHT_BOTTOM, "−S");
        }
        View::Polar => {
            // A half circle with rays at the mid, both channels and the sides.
            let base = at(0.0, 0.0);
            let arc: Vec<Pos2> = (0..=64)
                .map(|i| {
                    let a = PI * i as f32 / 64.0;
                    at(a.cos(), a.sin())
                })
                .collect();
            painter.add(Shape::line(arc, grid));
            for (angle, text) in [
                (FRAC_PI_2, "M"),
                (FRAC_PI_2 + FRAC_PI_4, "L"),
                (FRAC_PI_4, "R"),
                (PI, "+S"),
                (0.0, "−S"),
            ] {
                let end = at(angle.cos(), angle.sin());
                painter.line_segment([base, end], grid);
                let out = at(angle.cos() * 1.0, angle.sin() * 1.0)
                    + Vec2::new(angle.cos(), -angle.sin()) * 2.0;
                let align = if angle > FRAC_PI_2 + 0.1 {
                    Align2::LEFT_BOTTOM
                } else if angle < FRAC_PI_2 - 0.1 {
                    Align2::RIGHT_BOTTOM
                } else {
                    Align2::LEFT_TOP
                };
                let nudge = match align {
                    Align2::LEFT_BOTTOM => Vec2::new(4.0, -4.0),
                    Align2::RIGHT_BOTTOM => Vec2::new(-4.0, -4.0),
                    _ => Vec2::new(6.0, 4.0),
                };
                label(out + nudge, align, text);
            }
        }
    }

    let texture = state.texture.get_or_insert_with(|| {
        ui.ctx().load_texture("scope", state.image.clone(), TextureOptions::LINEAR)
    });
    if !state.paused {
        texture.set(state.image.clone(), TextureOptions::LINEAR);
    }
    painter.image(
        texture.id(),
        plot,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, uv_bottom)),
        Color32::WHITE,
    );

    let zoom_text = if params.auto_zoom.value() {
        format!("Auto zoom +{:.1} dB", state.zoom_db)
    } else {
        format!("Zoom +{:.1} dB", state.zoom_db)
    };
    painter.text(
        Pos2::new(rect.right() - 10.0, rect.bottom() - 8.0),
        Align2::RIGHT_BOTTOM,
        zoom_text,
        FontId::proportional(12.0),
        LABEL,
    );
    if state.paused {
        painter.text(
            Pos2::new(rect.left() + 10.0, rect.bottom() - 8.0),
            Align2::LEFT_BOTTOM,
            "Paused",
            FontId::proportional(12.0),
            WARN,
        );
    }
}

/// The correlation and balance bars under the scope.
fn bars(ui: &mut egui::Ui, rect: Rect, state: &State) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, PANEL);
    let inner = rect.shrink2(Vec2::new(14.0, 10.0));
    let row_height = inner.height() / 2.0;
    let label_width = 92.0;
    let value_width = 86.0;

    let row = |i: usize| {
        let top = inner.top() + row_height * i as f32;
        Rect::from_min_max(
            Pos2::new(inner.left() + label_width, top + 16.0),
            Pos2::new(inner.right() - value_width, top + row_height - 6.0),
        )
    };
    let x_in = |bar: Rect, t: f32| bar.left() + (t * 0.5 + 0.5).clamp(0.0, 1.0) * bar.width();

    // Correlation, from -1 to +1, filled from the centre.
    let bar = row(0);
    painter.text(
        Pos2::new(inner.left(), bar.center().y),
        Align2::LEFT_CENTER,
        "Correlation",
        FontId::proportional(14.0),
        TEXT,
    );
    painter.rect_filled(bar, 2.0, GRAPH);
    let c = state.correlation.clamp(-1.0, 1.0);
    let color = if c < 0.0 { CLIP } else if c < 0.3 { WARN } else { METER };
    let (a, b) = (x_in(bar, 0.0), x_in(bar, c));
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(a.min(b), bar.top()), Pos2::new(a.max(b), bar.bottom())),
        2.0,
        color.gamma_multiply(0.85),
    );
    for (t, text) in [(-1.0, "−1"), (0.0, "0"), (1.0, "+1")] {
        let x = x_in(bar, t);
        painter.line_segment([Pos2::new(x, bar.top()), Pos2::new(x, bar.bottom())], Stroke::new(1.0_f32, GRID));
        let align = match text {
            "−1" => Align2::LEFT_BOTTOM,
            "+1" => Align2::RIGHT_BOTTOM,
            _ => Align2::CENTER_BOTTOM,
        };
        painter.text(Pos2::new(x, bar.top() - 2.0), align, text, FontId::proportional(11.0), LABEL);
    }
    painter.text(
        Pos2::new(inner.right(), bar.center().y),
        Align2::RIGHT_CENTER,
        format!("{c:+.2}"),
        FontId::monospace(14.0),
        if c < 0.0 { CLIP } else { TEXT },
    );

    // Balance: a marker that leans to the louder side, full at 12 dB.
    let bar = row(1);
    painter.text(
        Pos2::new(inner.left(), bar.center().y),
        Align2::LEFT_CENTER,
        "Balance",
        FontId::proportional(14.0),
        TEXT,
    );
    painter.rect_filled(bar, 2.0, GRAPH);
    for (t, text) in [(-1.0, "L 12"), (-0.5, "6"), (0.0, "C"), (0.5, "6"), (1.0, "12 R")] {
        let x = x_in(bar, t);
        painter.line_segment([Pos2::new(x, bar.top()), Pos2::new(x, bar.bottom())], Stroke::new(1.0_f32, GRID));
        let align = match t {
            t if t < -0.9 => Align2::LEFT_BOTTOM,
            t if t > 0.9 => Align2::RIGHT_BOTTOM,
            _ => Align2::CENTER_BOTTOM,
        };
        painter.text(Pos2::new(x, bar.top() - 2.0), align, text, FontId::proportional(11.0), LABEL);
    }
    // Positive balance leans left.
    let x = x_in(bar, -state.balance_db / 12.0);
    painter.rect_filled(
        Rect::from_center_size(Pos2::new(x, bar.center().y), Vec2::new(5.0, bar.height())),
        2.0,
        ACCENT,
    );
    let db = state.balance_db;
    let text = if db.abs() < 0.05 {
        "C".to_owned()
    } else {
        format!("{:.1} {}", db.abs(), if db > 0.0 { "L" } else { "R" })
    };
    painter.text(
        Pos2::new(inner.right(), bar.center().y),
        Align2::RIGHT_CENTER,
        text,
        FontId::monospace(14.0),
        TEXT,
    );
}

/// Peak meters for L, R, M and S, and the width.
fn meters(ui: &mut egui::Ui, rect: Rect, state: &mut State) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, PANEL);
    let inner = rect.shrink(12.0);
    let top = inner.top() + 24.0;
    let bottom = inner.bottom() - 30.0;
    let y_for = |db: f32| top + (db / METER_FLOOR_DB).clamp(0.0, 1.0) * (bottom - top);

    // The dB scale on the left.
    let scale_x = inner.left() + 22.0;
    for db in (0..=60).step_by(6) {
        let text = if db == 0 { "0".to_owned() } else { format!("-{db}") };
        painter.text(
            Pos2::new(scale_x, y_for(-(db as f32))),
            Align2::RIGHT_CENTER,
            text,
            FontId::proportional(11.0),
            LABEL,
        );
    }

    let bar_width = 30.0;
    let gap = 8.0;
    let group_gap = 18.0;
    let names = ["L", "R", "M", "S"];
    let mut x = scale_x + 8.0;
    for i in 0..4 {
        if i == 2 {
            x += group_gap - gap;
        }
        let bar = Rect::from_min_max(Pos2::new(x, top), Pos2::new(x + bar_width, bottom));
        painter.text(
            Pos2::new(bar.center().x, inner.top()),
            Align2::CENTER_TOP,
            names[i],
            FontId::proportional(15.0),
            TEXT,
        );
        painter.rect_filled(bar, 2.0, GRAPH);
        let db = state.meters_db[i];
        let color = if db > -0.1 { CLIP } else if i < 2 { METER } else { ACCENT };
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(bar.left(), y_for(db)), bar.max),
            2.0,
            color.gamma_multiply(0.9),
        );

        // The highest level so far, as a line and a number. Click the number to reset it.
        let max = state.max_db[i];
        if max.is_finite() {
            let y = y_for(max.min(0.0));
            painter.line_segment(
                [Pos2::new(bar.left(), y), Pos2::new(bar.right(), y)],
                Stroke::new(1.5_f32, if max > -0.1 { CLIP } else { TEXT }),
            );
        }
        let max_rect = Rect::from_center_size(Pos2::new(bar.center().x, inner.bottom() - 10.0), Vec2::new(bar_width + gap, 20.0));
        let response = ui.interact(max_rect, ui.scope_id().with(("max", i)), Sense::click());
        painter.text(
            max_rect.center(),
            Align2::CENTER_CENTER,
            if max.is_finite() { format!("{max:.1}") } else { "-inf".to_owned() },
            FontId::monospace(12.0),
            if max > -0.1 { CLIP } else { TEXT },
        );
        if response.on_hover_text("Highest level so far. Click to reset.").clicked() {
            state.max_db[i] = f32::NEG_INFINITY;
        }
        x += bar_width + gap;
    }

    // Width: side energy over mid energy, from mono through 100% to more side than mid.
    let width_area = Rect::from_min_max(Pos2::new(inner.right() - 44.0, top), Pos2::new(inner.right(), bottom));
    painter.text(
        Pos2::new(width_area.center().x, inner.top()),
        Align2::CENTER_TOP,
        "Width",
        FontId::proportional(15.0),
        TEXT,
    );
    painter.rect_filled(width_area, 2.0, GRAPH);
    let y_width = |w: f32| bottom - (w / 2.0).clamp(0.0, 1.0) * (bottom - top);
    let width = state.width.max(0.0);
    let color = if width > 1.0 { CLIP } else { METER };
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(width_area.left(), y_width(width)), width_area.max),
        2.0,
        color.gamma_multiply(0.85),
    );
    for (w, label) in [(2.0, "200%"), (1.0, "100%"), (0.5, "50%"), (0.0, "mono")] {
        let y = y_width(w);
        painter.line_segment(
            [Pos2::new(width_area.left(), y), Pos2::new(width_area.right(), y)],
            Stroke::new(1.0_f32, Color32::from_white_alpha(40)),
        );
        painter.text(
            Pos2::new(width_area.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            label,
            FontId::proportional(11.0),
            LABEL,
        );
    }
    painter.text(
        Pos2::new(width_area.center().x, inner.bottom() - 10.0),
        Align2::CENTER_CENTER,
        format!("{:.0}%", width * 100.0),
        FontId::monospace(12.0),
        if width > 1.0 { CLIP } else { TEXT },
    );
}
