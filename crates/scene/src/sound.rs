//! Sound settings shared between Desktop (`rodio`) and Web (Web Audio API).

/// How loud the sounds are, a choice in the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Loudness {
    /// The sounds as they are made: their loudest samples 8 to 20 dB
    /// under full scale.
    #[default]
    Quiet,
    /// 3 dB louder.
    Medium,
    /// 6 dB louder.
    Loud,
}

impl Loudness {
    pub const ALL: [Loudness; 3] = [Loudness::Quiet, Loudness::Medium, Loudness::Loud];

    /// What the samples are multiplied by.
    pub fn gain(self) -> f32 {
        match self {
            Loudness::Quiet => 1.0,
            Loudness::Medium => std::f32::consts::SQRT_2,
            Loudness::Loud => 2.0,
        }
    }

    /// Its word in the settings.
    pub fn word(self) -> &'static str {
        match self {
            Loudness::Quiet => "Quiet",
            Loudness::Medium => "Medium",
            Loudness::Loud => "Loud",
        }
    }
}
