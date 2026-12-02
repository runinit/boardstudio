//! Low-profile LiPo pouch cells offered as Case battery sizes.
//!
//! The cell code reads `TTWWLL`: thickness, width and length, so `303450` is a
//! 3.0 × 34 × 50 mm cell. Every size stores its long edge as `x`, its short edge as
//! `y` and its thickness as `z`; placement may swap `x` and `y` to rotate the cell.
//! Only cells under 7 mm thick are listed, since thickness deepens the whole case.
use boardstudio_contracts::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatteryPreset {
    pub id: &'static str,
    pub capacity_mah: u32,
    pub size: Vec3,
}

const fn cell(
    id: &'static str,
    capacity_mah: u32,
    thickness: f64,
    width: f64,
    length: f64,
) -> BatteryPreset {
    BatteryPreset {
        id,
        capacity_mah,
        size: Vec3 {
            x: length,
            y: width,
            z: thickness,
        },
    }
}

pub const BATTERY_PRESETS: &[BatteryPreset] = &[
    cell("301230", 110, 3.0, 12.0, 30.0),
    cell("302025", 140, 3.0, 20.0, 25.0),
    cell("402030", 180, 4.0, 20.0, 30.0),
    cell("363035", 380, 3.6, 30.0, 35.0),
    cell("502035", 300, 5.0, 20.0, 35.0),
    cell("503040", 500, 5.0, 30.0, 40.0),
    cell("602040", 420, 6.0, 20.0, 40.0),
    cell("303450", 600, 3.0, 34.0, 50.0),
    cell("403450", 700, 4.0, 34.0, 50.0),
    cell("503450", 1000, 5.0, 34.0, 50.0),
    cell("603450", 1200, 6.0, 34.0, 50.0),
    cell("YDL546280", 4500, 5.4, 62.0, 80.0),
];

pub fn battery_preset(id: &str) -> Option<&'static BatteryPreset> {
    BATTERY_PRESETS.iter().find(|preset| preset.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_unique_thin_and_long_edge_first() {
        for (index, preset) in BATTERY_PRESETS.iter().enumerate() {
            assert!(preset.size.z < 7.0, "{} is too thick", preset.id);
            assert!(
                preset.size.x >= preset.size.y,
                "{} stores its long edge as x",
                preset.id
            );
            assert_eq!(battery_preset(preset.id), Some(preset));
            assert!(
                BATTERY_PRESETS[..index]
                    .iter()
                    .all(|other| other.id != preset.id)
            );
        }
        assert_eq!(
            battery_preset("503450").map(|p| p.size),
            Some(Vec3 {
                x: 50.0,
                y: 34.0,
                z: 5.0
            })
        );
        assert!(battery_preset("custom").is_none());
    }
}
