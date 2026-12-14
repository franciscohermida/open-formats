//! Daylight: Max's Sun Positioner (where the sun is, from a place, a date and a time, or set by hand) and its
//! Physical Sun & Sky environment. Evidence: sun-2027 (three Sun Positioners and an environment, every setting
//! odd), and sun-positions-2027 (554 azimuths and altitudes Max worked out, over five places, 1900 to 2100, every hour
//! of a day and two dates a month).
//!
//! **Where Max puts the sun is not where the sun is.** Max's sun differs from the real one by about a third of a
//! degree in 2026 and by more the further a date is from 2000 (1.4° in 1900). Measured against those 554 answers,
//! Max works the sun out in the equinox of J2000 (its longitude without the precession since then, with J2000's
//! obliquity) and turns it with the sidereal time of the date; and it reads the time through a 32-bit hour whose
//! minutes it takes back by truncation, so a time whose 32-bit hour rounds down loses a minute (6:40 is worked out as
//! 6:39; 6:20 rounds up and keeps its minute). [`max_sun`] does both. Measured as the angle between the two
//! directions, over dates spread through 2026 (two a month) it is 0.28° from Max at the median and 0.40° at worst,
//! where the true sun is 0.44° and 0.76° away; 0.52° at worst over 2015 to 2035 and 0.67° over the whole probe. What
//! is left changes with the season (nothing at the solstices and equinoxes, most near 1 February, 1 May, 1 August and
//! 1 November; about ±1.7 minutes of time in 2026) and grows away from 2000; it is not explained yet.

use crate::primitives::Param;
use crate::scene::{Node, Scene};

pub mod class_ids {
    pub const SUN_POSITIONER: (u32, u32) = (0x27fe_329c, 0x716f_5b25);
    pub const PHYSICAL_SUN_SKY: (u32, u32) = (0x2233_49b4, 0x562a_7d8b);
    /// The scene's Environment and Effects: its environment map at reference 5.
    pub const RENDER_ENVIRONMENT: (u32, u32) = (0xee44_8b23, 0);
}

/// Daylight saving: off, on all year, or on between two dates (month and day; a range may wrap the year, as in the
/// southern hemisphere: sun-2027's SunRanged, 5 October to 6 April, is on in January).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DaylightSaving {
    Off,
    Always,
    Between { start: (u32, u32), end: (u32, u32) },
}

/// A place, a date and a local time, as a Sun Positioner keeps them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SunTime {
    /// Degrees, north positive.
    pub latitude: f64,
    /// Degrees, east positive.
    pub longitude: f64,
    /// Hours from UTC, east positive.
    pub time_zone: f64,
    pub daylight_saving: DaylightSaving,
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hours: u32,
    pub minutes: u32,
}

/// The sun seen from a place: azimuth clockwise from north and altitude above the horizon, both in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SunAngles {
    pub azimuth: f64,
    pub altitude: f64,
}

/// The Julian Day of 0h UT on a Gregorian date (Meeus, chapter 7).
fn julian_day(year: i32, month: u32, day: u32) -> f64 {
    let (y, m) = if month <= 2 { (year - 1, month + 12) } else { (year, month) };
    let (y, m) = (f64::from(y), f64::from(m));
    let a = (y / 100.0).floor();
    let b = 2.0 - a + (a / 4.0).floor();
    (365.25 * (y + 4716.0)).floor() + (30.6001 * (m + 1.0)).floor() + f64::from(day) + b - 1524.5
}

/// Whether daylight saving is on that date.
fn saving(t: &SunTime) -> bool {
    match t.daylight_saving {
        DaylightSaving::Off => false,
        DaylightSaving::Always => true,
        DaylightSaving::Between { start, end } => {
            let at = (t.month, t.day);
            if start <= end { at >= start && at < end } else { at >= start || at < end }
        }
    }
}

/// The hour and minute Max works with: the hour as a 32-bit float, its minutes taken back by truncation (the
/// minute it loses at 6:40, 8:20, 19:10 and the rest; sun-positions-2027's sweep of a day every 20 minutes).
fn max_clock(hours: u32, minutes: u32) -> (f64, f64) {
    let x = hours as f32 + minutes as f32 / 60.0;
    let whole = x.floor();
    (f64::from(whole), f64::from(((x - whole) * 60.0).floor()))
}

/// The sun's azimuth and altitude as Max's Sun Positioner works them out (see the module's notes on how far that is
/// from the real sun, and from Max).
pub fn max_sun(t: &SunTime) -> SunAngles {
    let rad = std::f64::consts::PI / 180.0;
    let (h, m) = max_clock(t.hours, t.minutes);
    let ut = h + m / 60.0 - if saving(t) { 1.0 } else { 0.0 } - t.time_zone;
    let n = julian_day(t.year, t.month, t.day) + ut / 24.0 - 2_451_545.0;
    let c = n / 36_525.0;
    // The sun's apparent longitude of date (Meeus' low-precision series, as NOAA's), less general precession since
    // J2000: its longitude in the equinox of J2000.
    let mean = 280.46646 + c * (36000.76983 + c * 0.0003032);
    let anomaly = (357.52911 + c * (35999.05029 - 0.0001537 * c)) * rad;
    let centre =
        anomaly.sin() * (1.914602 - c * (0.004817 + 0.000014 * c)) + (2.0 * anomaly).sin() * (0.019993 - 0.000101 * c) + (3.0 * anomaly).sin() * 0.000289;
    let node = (125.04 - 1934.136 * c) * rad;
    let precession = (5029.0966 * c + 1.11113 * c * c) / 3600.0;
    let longitude = (mean + centre - 0.00569 - 0.00478 * node.sin() - precession) * rad;
    let obliquity = 23.439_291_1 * rad;
    let right_ascension = (obliquity.cos() * longitude.sin()).atan2(longitude.cos());
    let declination = (obliquity.sin() * longitude.sin()).asin();
    // Greenwich mean sidereal time of date (Meeus 12.4), turned to the place.
    let sidereal = 280.460_618_37 + 360.985_647_366_29 * n + 0.000_387_933 * c * c;
    let hour_angle = (sidereal + t.longitude) * rad - right_ascension;
    let latitude = t.latitude * rad;
    let altitude = (latitude.sin() * declination.sin() + latitude.cos() * declination.cos() * hour_angle.cos()).clamp(-1.0, 1.0).asin();
    let azimuth = hour_angle.sin().atan2(hour_angle.cos() * latitude.sin() - declination.tan() * latitude.cos());
    SunAngles { azimuth: (azimuth / rad + 180.0).rem_euclid(360.0), altitude: altitude / rad }
}

/// The direction toward the sun in Max's world (Z up), from its azimuth and altitude and the Sun Positioner's north:
/// north is +Y turned by `north` degrees clockwise (sun-2027 and the probe's manual positions: azimuth 90.72 at
/// north 0 lies along +X, at north 30 it is turned 30° on toward −Y).
pub fn sun_direction(angles: SunAngles, north: f64) -> [f64; 3] {
    let rad = std::f64::consts::PI / 180.0;
    let (azimuth, altitude) = ((angles.azimuth + north) * rad, angles.altitude * rad);
    [azimuth.sin() * altitude.cos(), azimuth.cos() * altitude.cos(), altitude.sin()]
}

/// A Sun Positioner, as a file keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct SunPositioner {
    /// Object number in `Scene`.
    pub index: usize,
    /// By date and time, or set by hand (`manual_position`).
    pub manual: bool,
    pub time: SunTime,
    /// The sun's place relative to the compass, in Max's units, when it is set by hand.
    pub manual_position: [f32; 3],
    /// Degrees the compass's north is turned clockwise from +Y.
    pub north: f32,
    /// How far from the compass the sun is drawn.
    pub distance: f32,
    pub compass_radius: f32,
    /// The direction toward the sun in the Sun Positioner's own space (Z up), a unit vector: worked out from the date
    /// and time ([`max_sun`], [`sun_direction`]), or the manual position's.
    pub direction: [f32; 3],
    /// Its azimuth and altitude, as Max would show them.
    pub angles: SunAngles,
}

/// The Physical Sun & Sky environment's settings, as a file keeps them (sun-2027's every one odd, read back exactly).
#[derive(Debug, Clone, PartialEq)]
pub struct PhysicalSunSky {
    pub index: usize,
    /// The node of the Sun Positioner it takes the sun from, when one is picked.
    pub sun_node: Option<usize>,
    pub global_intensity: f32,
    pub haze: f32,
    pub sun_enabled: bool,
    pub sun_disc_intensity: f32,
    pub sun_glow_intensity: f32,
    /// The sun disc's size, 1 for the real sun's (Max's percent over 100).
    pub sun_disc_scale: f32,
    pub sky_intensity: f32,
    /// Linear 0 to 1, as Max keeps them.
    pub night_color: [f32; 3],
    pub night_intensity: f32,
    pub horizon_height: f32,
    pub horizon_blur: f32,
    pub ground_color: [f32; 3],
    pub saturation: f32,
    pub tint: [f32; 3],
    /// 0 automatic, 1 Perez all-weather (with the two illuminances below), 2 CIE.
    pub illuminance_model: i32,
    pub perez_diffuse_horizontal: f32,
    pub perez_direct_normal: f32,
}

impl Scene {
    /// The Sun Positioner a node shows. Its parameter block (sun-2027): 0 show compass, 1 compass radius, 2 sun
    /// distance, 3 mode (0 manual, 1 date and time), 4 hours, 5 minutes, 6 day, 7 month, 8 year, 9 time zone, 10
    /// daylight saving, 21 use a date range, 22 and 23 its start day and month, 24 and 25 its end day and month, 11
    /// the location's name, 12 latitude, 13 longitude, 14 north, 15 the manual position; 16 to 19 (the Julian day,
    /// seconds, azimuth and altitude) are worked out when shown and kept as nothing or 0.
    pub fn sun_positioner(&self, node: &Node) -> Option<SunPositioner> {
        let index = self.base_object(node)?;
        if self.class_of(index)?.class_id != class_ids::SUN_POSITIONER {
            return None;
        }
        // A block that can't be read gives no Sun Positioner, rather than one made of defaults. A setting missing
        // from a block that can takes Max's default. An animated setting (a sun study's

        // keyed time) is read as whatever the block holds: not probed.
        let params = self.param_block(self.reference(index, 0)?)?;
        let by = |id: u16| params.iter().find(|p| p.index == id);
        let float = |id: u16, default: f32| by(id).map_or(default, Param::float);
        let int = |id: u16, default: i32| by(id).map_or(default, Param::int);
        let on = |id: u16, default: bool| by(id).map_or(default, |p| p.int() != 0);
        let daylight_saving = if !on(10, true) {
            DaylightSaving::Off
        } else if on(21, false) {
            DaylightSaving::Between { start: (int(23, 3) as u32, int(22, 15) as u32), end: (int(25, 11) as u32, int(24, 1) as u32) }
        } else {
            DaylightSaving::Always
        };
        let time = SunTime {
            latitude: f64::from(float(12, 37.795)),
            longitude: f64::from(float(13, -122.394)),
            time_zone: f64::from(float(9, -8.0)),
            daylight_saving,
            year: int(8, 2026),
            month: int(7, 6).clamp(1, 12) as u32,
            day: int(6, 21).clamp(1, 31) as u32,
            hours: int(4, 12).clamp(0, 23) as u32,
            minutes: int(5, 0).clamp(0, 59) as u32,
        };
        let manual = int(3, 1) == 0;
        let manual_position = by(15).and_then(|p| Some([p.f32_at(0)?, p.f32_at(1)?, p.f32_at(2)?])).unwrap_or([0.0; 3]);
        let north = float(14, 0.0);
        let (angles, direction) = if manual {
            // Set by hand: the direction is the position's, and the angles are read back from it. A position at the
            // compass itself (0, 0, 0, what a dated positioner keeps) has no direction: taken as overhead, which Max's
            // own handling of it is not probed.
            let [x, y, z] = manual_position.map(f64::from);
            let length = (x * x + y * y + z * z).sqrt();
            let d = if length > 1e-9 { [x / length, y / length, z / length] } else { [0.0, 0.0, 1.0] };
            let azimuth = (d[0].atan2(d[1]).to_degrees() - f64::from(north)).rem_euclid(360.0);
            (SunAngles { azimuth, altitude: d[2].clamp(-1.0, 1.0).asin().to_degrees() }, d)
        } else {
            let angles = max_sun(&time);
            (angles, sun_direction(angles, f64::from(north)))
        };
        Some(SunPositioner {
            index,
            manual,
            time,
            manual_position,
            north,
            distance: float(2, 40.0),
            compass_radius: float(1, 10.0),
            direction: direction.map(|v| v as f32),
            angles,
        })
    }

    /// The scene's environment map, when it is a Physical Sun & Sky (Environment and Effects: the RenderEnvironment
    /// object, its map at reference 5). Whether Environment's Use Map is on is not read yet: a map kept but switched
    /// off is returned all the same. Its parameter block (sun-2027): 0 the Sun Positioner's node (a reference of
    /// the block), 1 global intensity, 2 haze, 18 sun enabled, 3 disc intensity, 4 glow intensity, 5 disc scale (14
    /// the same as a percent), 6 sky intensity, 7 night colour, 8 night intensity, 9 horizon height, 10 horizon blur,
    /// 11 ground colour, 12 saturation, 13 tint, 15 illuminance model, 16 and 17 Perez's diffuse horizontal and
    /// direct normal illuminance.
    pub fn physical_sun_sky(&self) -> Option<PhysicalSunSky> {
        let environment = (0..self.object_count()).find(|&i| self.class_of(i).is_some_and(|c| c.class_id == class_ids::RENDER_ENVIRONMENT))?;
        let index = self.reference(environment, 5)?;
        if self.class_of(index)?.class_id != class_ids::PHYSICAL_SUN_SKY {
            return None;
        }
        let block = self.reference(index, 0)?;
        let params = self.param_block(block)?;
        let by = |id: u16| params.iter().find(|p| p.index == id);
        let float = |id: u16, default: f32| by(id).map_or(default, Param::float);
        let color = |id: u16, default: [f32; 3]| by(id).and_then(Param::color).map_or(default, |c| [c[0], c[1], c[2]]);
        Some(PhysicalSunSky {
            index,
            sun_node: self.reference(block, 0),
            global_intensity: float(1, 1.0),
            haze: float(2, 0.0),
            sun_enabled: by(18).is_none_or(|p| p.int() != 0),
            sun_disc_intensity: float(3, 1.0),
            sun_glow_intensity: float(4, 1.0),
            sun_disc_scale: float(5, 1.0),
            sky_intensity: float(6, 1.0),
            night_color: color(7, [1.0; 3]),
            night_intensity: float(8, 1.0),
            horizon_height: float(9, 0.0),
            horizon_blur: float(10, 0.1),
            ground_color: color(11, [0.2; 3]),
            saturation: float(12, 1.0),
            tint: color(13, [1.0; 3]),
            illuminance_model: by(15).map_or(0, Param::int),
            perez_diffuse_horizontal: float(16, 10000.0),
            perez_direct_normal: float(17, 50000.0),
        })
    }
}
