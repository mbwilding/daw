//! The amp sim's blocks: an amp or pedal played by a neural capture (a NAM model on its slot),
//! and a speaker cabinet heard through a microphone, made here or from an impulse response.

use super::{Param, Unit, p};
use serde::{Deserialize, Serialize};

/// How many knobs a captured model can take, for models trained on their gear's settings.
pub const AMP_KNOBS: usize = 8;

/// A neural capture of an amp or pedal: its model is the slot's `model` file. A tone stack
/// after it shapes captures made at one setting, and a conditioned model's own knobs set the
/// captured gear's controls.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Amp {
    pub input_db: f32,
    pub output_db: f32,
    pub bass_db: f32,
    pub mid_db: f32,
    pub treble_db: f32,
    pub presence_db: f32,
    pub depth_db: f32,
    /// How much of a slimmable model runs, trading sound for less work: 1 all of it.
    pub size: f32,
    /// A conditioned model's knobs, 0 to 1, in its order.
    pub knobs: [f32; AMP_KNOBS],
    /// Bring the model's output to a common loudness, from what it says it plays at.
    pub normalize: bool,
    /// Gate the input below this level, as the NAM plugin does; -100 is off.
    pub gate_db: f32,
}

impl Default for Amp {
    fn default() -> Self {
        Amp { input_db: 0.0, output_db: 0.0, bass_db: 0.0, mid_db: 0.0, treble_db: 0.0, presence_db: 0.0, depth_db: 0.0, size: 1.0, knobs: [0.5; AMP_KNOBS], normalize: true, gate_db: -100.0 }
    }
}

impl Amp {
    fields! { $
        pub(super) fn (this, i) {
            match i {
                0..8 => [r!(this.input_db), r!(this.output_db), r!(this.bass_db), r!(this.mid_db), r!(this.treble_db), r!(this.presence_db), r!(this.depth_db), r!(this.gate_db)].into_iter().nth(i),
                8 => Some(r!(this.size)),
                _ => at!(this.knobs, i - 9),
            }
        }
    }
}

pub static AMP: std::sync::LazyLock<Vec<Param>> = std::sync::LazyLock::new(|| {
    let mut v = vec![
        p("Input", -24.0, 24.0, 0.0, Unit::Db, false),
        p("Output", -36.0, 24.0, 0.0, Unit::Db, false),
        p("Bass", -12.0, 12.0, 0.0, Unit::Db, false),
        p("Mid", -12.0, 12.0, 0.0, Unit::Db, false),
        p("Treble", -12.0, 12.0, 0.0, Unit::Db, false),
        p("Presence", -12.0, 12.0, 0.0, Unit::Db, false),
        p("Depth", -12.0, 12.0, 0.0, Unit::Db, false),
        p("Gate", -100.0, 0.0, -100.0, Unit::Db, false),
        p("Size", 0.0, 1.0, 1.0, Unit::Percent, false),
    ];
    v.extend((0..AMP_KNOBS).map(|k| Param { name: Box::leak(format!("Knob {}", k + 1).into_boxed_str()), ..p("", 0.0, 1.0, 0.5, Unit::Percent, false) }));
    v
});

/// A speaker's voicing. The names describe the sound, not any maker's product.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    /// Warm, rounded and woody, with soft highs.
    #[default]
    British25,
    /// Forward upper mids and a bite around 2 to 4 kHz.
    British30,
    /// Glassy highs, loose lows and scooped mids.
    AmericanAlnico,
    /// Tight and mid forward, from a ten inch.
    American10,
    /// Big lows and a dark top, from a fifteen.
    Jazz15,
    /// A bass cab of ten inch speakers with a horn for the top.
    Bass410,
    /// A bass cab of one fifteen: deep and round.
    Bass115,
    /// A wall of ten inch bass speakers: thick low mids.
    Bass810,
}

impl Speaker {
    pub const ALL: [Speaker; 8] = [Speaker::British25, Speaker::British30, Speaker::AmericanAlnico, Speaker::American10, Speaker::Jazz15, Speaker::Bass410, Speaker::Bass115, Speaker::Bass810];

    pub const fn name(self) -> &'static str {
        match self {
            Speaker::British25 => "British 25",
            Speaker::British30 => "British 30",
            Speaker::AmericanAlnico => "American alnico",
            Speaker::American10 => "American 10",
            Speaker::Jazz15 => "Jazz 15",
            Speaker::Bass410 => "Bass 4x10",
            Speaker::Bass115 => "Bass 1x15",
            Speaker::Bass810 => "Bass 8x10",
        }
    }

    pub const fn bass(self) -> bool {
        matches!(self, Speaker::Bass410 | Speaker::Bass115 | Speaker::Bass810)
    }
}

/// The microphone on the cab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mic {
    /// A dynamic: a presence lift, tight lows, strong proximity.
    #[default]
    Dynamic,
    /// A large diaphragm dynamic for kick and bass: deep, scooped mids.
    BigDynamic,
    /// A ribbon: dark and smooth, the most proximity.
    Ribbon,
    /// A condenser: flat and open, with air.
    Condenser,
}

impl Mic {
    pub const ALL: [Mic; 4] = [Mic::Dynamic, Mic::BigDynamic, Mic::Ribbon, Mic::Condenser];

    pub const fn name(self) -> &'static str {
        match self {
            Mic::Dynamic => "Dynamic",
            Mic::BigDynamic => "Big dynamic",
            Mic::Ribbon => "Ribbon",
            Mic::Condenser => "Condenser",
        }
    }
}

/// A speaker cabinet heard through a microphone: made here from its speaker, back, mic and
/// placement, or the impulse response file on its slot.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Cab {
    /// Generate a response from the speaker and mic when no IR file is loaded.
    pub synthetic: bool,
    pub speaker: Speaker,
    pub mic: Mic,
    /// A closed back: tighter lows with a resonant thump; open, looser and airier.
    pub closed: bool,
    /// Where the mic points, from the center of the dust cap (0) to the cone's edge (1).
    pub position: f32,
    /// How far the mic is from the grille, in cm.
    pub distance: f32,
    /// How far the mic is turned off axis, in degrees.
    pub angle: f32,
    /// How much of the room a second, distant mic adds.
    pub room: f32,
    /// The cab's low resonance, lifted or lowered.
    pub thump_db: f32,
    pub low_cut: f32,
    pub high_cut: f32,
    pub output_db: f32,
    /// How much of the cab is heard against what reaches it.
    pub mix: f32,
}

impl Default for Cab {
    fn default() -> Self {
        Cab { synthetic: false, speaker: Speaker::British25, mic: Mic::Dynamic, closed: true, position: 0.3, distance: 2.0, angle: 0.0, room: 0.0, thump_db: 0.0, low_cut: 20.0, high_cut: 20_000.0, output_db: 0.0, mix: 1.0 }
    }
}

impl Cab {
    fields! { $
        pub(super) fn (this, i) {
            [r!(this.position), r!(this.distance), r!(this.angle), r!(this.room), r!(this.thump_db), r!(this.low_cut), r!(this.high_cut), r!(this.output_db), r!(this.mix)].into_iter().nth(i)
        }
    }

    /// What shapes the response it makes, folded to a number: a change means making it again
    /// off the audio thread.
    pub fn shaping(&self) -> u32 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.synthetic, self.speaker, self.mic, self.closed).hash(&mut h);
        for v in [self.position, self.distance, self.angle, self.room, self.thump_db] {
            v.to_bits().hash(&mut h);
        }
        h.finish() as u32
    }
}

pub const CAB: [Param; 9] = [
    p("Position", 0.0, 1.0, 0.3, Unit::Percent, false),
    p("Distance", 0.0, 100.0, 2.0, Unit::Plain, false),
    p("Angle", 0.0, 90.0, 0.0, Unit::Plain, false),
    p("Room", 0.0, 1.0, 0.0, Unit::Percent, false),
    p("Thump", -12.0, 12.0, 0.0, Unit::Db, false),
    p("Low cut", 20.0, 500.0, 20.0, Unit::Hz, true),
    p("High cut", 2000.0, 20_000.0, 20_000.0, Unit::Hz, true),
    p("Output", -24.0, 24.0, 0.0, Unit::Db, false),
    p("Mix", 0.0, 1.0, 1.0, Unit::Percent, false),
];
