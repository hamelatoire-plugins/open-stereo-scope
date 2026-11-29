use nih_plug::prelude::*;
use stereo_scope::ScopePlugin;

fn main() {
    nih_export_standalone::<ScopePlugin>();
}
