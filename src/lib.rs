use nice_plug::prelude::*;
use nice_plug_egui::EguiEditorState;
use std::sync::atomic::Ordering;
use std::sync::Arc;

mod editor;
pub mod scope;
pub mod stereo;

use stereo::{Monitor, SampleRing, StereoMeter};

/// How long the correlation, width and balance are measured over, in seconds.
const METER_SECONDS: f32 = 0.3;
/// Sample pairs kept for the scope: the editor reads at most half, about 170 ms at 96 kHz,
/// which covers a slow frame.
const RING_PAIRS: usize = 1 << 15;

/// What the audio thread hands to the editor.
pub struct Shared {
    /// The input's sample pairs, for the scope.
    pub ring: SampleRing,
    /// The highest absolute sample of L, R, M and S since the editor last took them, as gains.
    pub peaks: [AtomicF32; 4],
    pub correlation: AtomicF32,
    pub width: AtomicF32,
    pub balance_db: AtomicF32,
}

#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    #[id = "scope"]
    #[name = "Scope"]
    Scope,
    #[id = "polar"]
    #[name = "Polar"]
    Polar,
}

pub struct ScopePlugin {
    params: Arc<ScopeParams>,
    editor_state: Arc<EguiEditorState>,
    shared: Arc<Shared>,
    /// Created in `activate()`, once the sample rate is known.
    meter: Option<StereoMeter>,
}

#[derive(Params)]
pub struct ScopeParams {
    /// What leaves the plugin: the input as is, or one of its parts on both channels.
    #[id = "monitor"]
    pub monitor: EnumParam<Monitor>,

    #[id = "output"]
    pub output: FloatParam,

    /// How long the scope's trail takes to fade to about a third, in milliseconds.
    #[id = "persistence"]
    pub persistence: FloatParam,

    /// How far the scope is magnified, in dB, when auto-zoom is off.
    #[id = "zoom"]
    pub zoom: FloatParam,

    #[id = "auto-zoom"]
    pub auto_zoom: BoolParam,

    #[id = "view"]
    pub view: EnumParam<View>,
}

impl Default for ScopeParams {
    fn default() -> Self {
        Self {
            monitor: EnumParam::new("Monitor", Monitor::Stereo),
            output: FloatParam::new(
                "Output",
                util::db_to_gain(0.0),
                FloatRange::Skewed {
                    min: util::db_to_gain(-24.0),
                    max: util::db_to_gain(24.0),
                    factor: FloatRange::gain_skew_factor(-24.0, 24.0),
                },
            )
            .with_smoother(SmoothingStyle::Logarithmic(50.0))
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_gain_to_db(2))
            .with_string_to_value(formatters::s2v_f32_gain_to_db()),
            persistence: FloatParam::new(
                "Persistence",
                150.0,
                FloatRange::Skewed {
                    min: 10.0,
                    max: 3000.0,
                    factor: FloatRange::skew_factor(-2.0),
                },
            )
            .with_step_size(1.0)
            .with_unit(" ms"),
            zoom: FloatParam::new(
                "Zoom",
                0.0,
                FloatRange::Linear {
                    min: 0.0,
                    max: scope::MAX_ZOOM_DB,
                },
            )
            .with_step_size(0.5)
            .with_unit(" dB"),
            auto_zoom: BoolParam::new("Auto Zoom", true),
            view: EnumParam::new("View", View::Scope),
        }
    }
}

impl Default for ScopePlugin {
    fn default() -> Self {
        Self {
            params: Arc::new(ScopeParams::default()),
            editor_state: editor::default_state(),
            shared: Arc::new(Shared {
                ring: SampleRing::new(RING_PAIRS),
                peaks: Default::default(),
                correlation: AtomicF32::new(1.0),
                width: AtomicF32::new(0.0),
                balance_db: AtomicF32::new(0.0),
            }),
            meter: None,
        }
    }
}

impl ScopePlugin {
    fn publish(&mut self) {
        let Some(meter) = self.meter.as_mut() else {
            return;
        };
        for (shared, peak) in self.shared.peaks.iter().zip(meter.take_peaks()) {
            if peak > shared.load(Ordering::Relaxed) {
                shared.store(peak, Ordering::Relaxed);
            }
        }
        let reading = meter.reading();
        self.shared.correlation.store(reading.correlation, Ordering::Relaxed);
        self.shared.width.store(reading.width, Ordering::Relaxed);
        self.shared.balance_db.store(reading.balance_db, Ordering::Relaxed);
    }
}

impl Plugin for ScopePlugin {
    const NAME: &'static str = "Open Stereo Scope";
    const VENDOR: &'static str = "hamelatoire";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    // Stereo only: a scope of a mono signal is a vertical line.
    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: NonZeroU32::new(2),
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];

    type Editor = editor::Editor;
    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        editor::create(self.editor_state.clone(), self.params.clone(), self.shared.clone())
    }

    fn activate(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _context: &mut impl ActivateContext<Self>,
    ) -> bool {
        self.meter = Some(StereoMeter::new(buffer_config.sample_rate, METER_SECONDS));
        true
    }

    fn reset(&mut self) {
        if let Some(meter) = self.meter.as_mut() {
            meter.reset();
        }
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        // Measuring only matters while someone can see the result. The monitor mode and the
        // gain always apply.
        let measure = self.editor_state.is_open();
        let monitor = self.params.monitor.value();

        for mut samples in buffer.iter_samples() {
            let gain = self.params.output.smoothed.next();
            let (Some(l), Some(r)) = (samples.get_mut(0).copied(), samples.get_mut(1).copied())
            else {
                continue;
            };
            if measure {
                self.shared.ring.push(l, r);
                if let Some(meter) = self.meter.as_mut() {
                    meter.push(l, r);
                }
            }
            let (out_l, out_r) = monitor.apply(l, r);
            for (channel, out) in [(0, out_l), (1, out_r)] {
                if let Some(sample) = samples.get_mut(channel) {
                    *sample = out * gain;
                }
            }
        }

        if measure {
            self.publish();
        }
        ProcessStatus::Normal
    }
}

impl ClapPlugin for ScopePlugin {
    const CLAP_ID: &'static str = "com.hamelatoire.stereo-scope";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("A stereo scope with correlation, width and balance meters");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Analyzer,
        ClapFeature::Stereo,
    ];
}

impl Vst3Plugin for ScopePlugin {
    const VST3_CLASS_ID: [u8; 16] = *b"HamelatoireStrSc";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Analyzer];
}

nice_export_clap!(ScopePlugin);
nice_export_vst3!(ScopePlugin);
