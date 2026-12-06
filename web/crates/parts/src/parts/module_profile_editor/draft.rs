//! Local module profile, measured-volume, and rotary drafts plus their selection-scoped edit state.
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ModuleProfileDraft {
    pub(super) volumes: Vec<ModuleVolume>,
    pub(super) openings: Vec<ModuleVolume>,
    pub(super) models: Vec<PartModel>,
}

impl ModuleProfileDraft {
    pub(super) fn from_definition(definition: &ModuleDefinition) -> Self {
        Self {
            volumes: definition.volumes.clone(),
            openings: definition.openings.clone(),
            models: definition.models.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ModuleVolumeDraft {
    pub(super) x: Option<f64>,
    pub(super) y: Option<f64>,
    pub(super) width: Option<f64>,
    pub(super) depth: Option<f64>,
    pub(super) z: Option<f64>,
    pub(super) height: Option<f64>,
    pub(super) source: String,
    pub(super) purpose: String,
    pub(super) qualified: bool,
}

impl Default for ModuleVolumeDraft {
    fn default() -> Self {
        Self {
            x: Some(0.0),
            y: Some(0.0),
            width: None,
            depth: None,
            z: None,
            height: None,
            source: String::new(),
            purpose: "occupied".into(),
            qualified: false,
        }
    }
}

/// Measured `[x, y, width, depth, z, height]` of a complete, positive, finite, sourced volume draft.
pub(super) type MeasuredBox = [f64; 6];

impl ModuleVolumeDraft {
    pub(super) fn measured(&self) -> Result<MeasuredBox, String> {
        let (Some(x), Some(y), Some(width), Some(depth), Some(z), Some(height)) =
            (self.x, self.y, self.width, self.depth, self.z, self.height)
        else {
            return Err("Enter measured dimensions, a Z position and source evidence.".into());
        };
        if [x, y, width, depth, z, height]
            .iter()
            .any(|value| !value.is_finite())
            || width <= 0.0
            || depth <= 0.0
            || height <= 0.0
            || self.source.trim().is_empty()
        {
            return Err(
                "Enter positive finite dimensions, a Z position and dimension evidence.".into(),
            );
        }
        Ok([x, y, width, depth, z, height])
    }

    /// The axis-aligned footprint rectangle centred on the measured X/Y.
    pub(super) fn into_volume(self, id: String, measured: MeasuredBox) -> ModuleVolume {
        let [x, y, width, depth, z, height] = measured;
        let half_width = width / 2.0;
        let half_depth = depth / 2.0;
        ModuleVolume {
            id,
            geometry: CaseOpening {
                points: vec![
                    Vec2 {
                        x: x - half_width,
                        y: y - half_depth,
                    },
                    Vec2 {
                        x: x + half_width,
                        y: y - half_depth,
                    },
                    Vec2 {
                        x: x + half_width,
                        y: y + half_depth,
                    },
                    Vec2 {
                        x: x - half_width,
                        y: y + half_depth,
                    },
                ],
                z,
                height,
            },
            purpose: self.purpose,
            source: self.source.trim().into(),
            qualified: self.qualified,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ModuleRotaryDraft {
    pub(super) a: String,
    pub(super) b: String,
    pub(super) common: String,
    pub(super) steps: Option<u16>,
    pub(super) triggers_per_rotation: Option<u16>,
    pub(super) driver: String,
}

impl ModuleRotaryDraft {
    pub(super) fn from_profile(profile: Option<&RotaryProfile>) -> Self {
        Self {
            a: profile.map(|profile| profile.a.clone()).unwrap_or_default(),
            b: profile.map(|profile| profile.b.clone()).unwrap_or_default(),
            common: profile
                .map(|profile| profile.common.clone())
                .unwrap_or_default(),
            steps: profile.and_then(|profile| profile.steps),
            triggers_per_rotation: profile.and_then(|profile| profile.triggers_per_rotation),
            driver: profile
                .and_then(|profile| profile.driver.as_ref())
                .map(|driver| match driver {
                    EncoderDriver::Ec11 => "ec11".into(),
                })
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone)]
pub(super) struct ModuleProfileError {
    pub(super) generation: u64,
    pub(super) message: String,
}

/// A committed numeric field only counts as a pulse count when it is a whole u16.
pub(super) fn whole_u16(number: f64) -> Option<u16> {
    (number.fract() == 0.0 && (0.0..=f64::from(u16::MAX)).contains(&number))
        .then_some(number as u16)
}

pub(super) fn rotary_profile_from_draft(
    draft: &ModuleRotaryDraft,
) -> Result<RotaryProfile, String> {
    let a = draft.a.trim();
    let b = draft.b.trim();
    let common = draft.common.trim();
    let steps = draft.steps;
    let triggers_per_rotation = draft.triggers_per_rotation;
    if a.is_empty()
        || b.is_empty()
        || common.is_empty()
        || a == b
        || a == common
        || b == common
        || draft.driver != "ec11"
        || steps.is_none_or(|value| value == 0)
        || triggers_per_rotation.is_none_or(|value| value == 0)
    {
        return Err("Enter distinct A, B and common terminals and positive whole-number pulses and actions per rotation.".into());
    }
    Ok(RotaryProfile {
        a: a.into(),
        b: b.into(),
        common: common.into(),
        steps,
        triggers_per_rotation,
        driver: Some(EncoderDriver::Ec11),
    })
}

// A dirty edit belongs to its selection lifetime. Clean fields follow accepted revisions,
// including Undo and Redo, even when the other half of the form is dirty.
type ProfileEdit<T> = Signal<Option<(u64, T)>>;

/// One half of the form: the effective value (dirty edit for this generation,
/// otherwise the accepted baseline) and its dirty-edit slot.
pub(super) struct ProfileDraft<T: 'static> {
    pub(super) value: Callback<(), T>,
    pub(super) edit: ProfileEdit<T>,
}

impl<T: 'static> Clone for ProfileDraft<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static> Copy for ProfileDraft<T> {}

impl<T: Clone + 'static> ProfileDraft<T> {
    pub(super) fn current(self) -> T {
        self.value.call(())
    }

    pub(super) fn edit(mut self, generation: u64, change: impl FnOnce(&mut T)) {
        let mut next = self.value.call(());
        change(&mut next);
        self.edit.set(Some((generation, next)));
    }

    pub(super) fn clear(mut self) {
        self.edit.set(None);
    }
}

pub(super) fn use_profile_draft<T: Clone + 'static>(
    generation: u64,
    baseline: &T,
) -> ProfileDraft<T> {
    let edit = use_signal(|| None::<(u64, T)>);
    let baseline = baseline.clone();
    let value = use_callback(move |()| {
        edit()
            .filter(|(g, _)| *g == generation)
            .map_or_else(|| baseline.clone(), |(_, value)| value)
    });
    ProfileDraft { value, edit }
}
