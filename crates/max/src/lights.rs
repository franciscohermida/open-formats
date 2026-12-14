//! Lights and cameras: what a node shows when its object is one. Values come through the
//! generated `param_names.rs` where the parameter-id oracle mapped them, and from the entries
//! below where it could not (each checked against a scene of lights and cameras Max saved).

use crate::primitives::Param;
use crate::scene::{Node, Scene};

pub mod class_ids {
    pub const OMNI: (u32, u32) = (0x1011, 0);
    pub const TARGET_SPOT: (u32, u32) = (0x1012, 0);
    pub const FREE_DIRECT: (u32, u32) = (0x1013, 0);
    pub const FREE_SPOT: (u32, u32) = (0x1014, 0);
    pub const TARGET_DIRECT: (u32, u32) = (0x1015, 0);
    pub const VRAY_LIGHT: (u32, u32) = (0x3c55_75a1, 0x5fd6_02df);
    pub const VRAY_SUN: (u32, u32) = (0x732c_0383, 0x7d99_3776);
    pub const VRAY_IES: (u32, u32) = (0x2eaf_2f07, 0x7ec4_4f31);
    pub const FREE_CAMERA: (u32, u32) = (0x1001, 0);
    pub const TARGET_CAMERA: (u32, u32) = (0x1002, 0);
    pub const PHYSICAL_CAMERA: (u32, u32) = (0x4669_7218, 0x28e8_008d);
    pub const VRAY_PHYSICAL_CAMERA: (u32, u32) = (0x405e_3fee, 0x4f65_13be);
}

const LIGHT_SUPER_CLASS: u32 = 0x30;
const CAMERA_SUPER_CLASS: u32 = 0x20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightKind {
    /// Shines all round from a point: Omni, a VRayLight sphere.
    Point,
    /// A cone along the light's −Z axis.
    Spot,
    /// Parallel rays along the light's −Z axis: a directional light, VRaySun.
    Directional,
    /// A rectangle emitting along its −Z axis: a VRayLight plane.
    Rect,
    /// A disc emitting along its −Z axis.
    Disc,
    /// Light from every direction, as from the sky: a VRayLight dome.
    Dome,
    /// Light from a mesh; drawn as a point.
    Mesh,
    /// A photometric web (IES file); drawn as a point.
    Ies,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    /// Object number in `Scene`.
    pub index: usize,
    pub class: String,
    pub kind: LightKind,
    pub on: bool,
    /// Linear 0 to 1.
    pub color: [f32; 3],
    /// The light's own multiplier, in its own units (V-Ray's default for a VRayLight is
    /// "image", where 1 is a light as bright as white).
    pub intensity: f32,
    /// The units `intensity` is in, for a VRayLight (its `normalizeColor`): 0 image (default), 1
    /// luminous power (lm), 2 luminance (lm/m²/sr), 3 radiant power (W), 4 radiance (W/m²/sr).
    /// A photometric light's: 5 lumens, 6 candelas, 7 lux at a distance (only candelas checked).
    /// V-Ray converts the multiplier when the units change (a softbox made at 42.5 and switched to
    /// watts keeps 5.6 W).
    pub units: Option<i32>,
    /// For lux at a distance (units 7), the distance.
    pub distance: Option<f32>,
    /// Full length (along local Y) and width (along local X) of a rectangle; a disc's or sphere's
    /// radius in both.
    pub size: Option<[f32; 2]>,
    /// A spot's hotspot and falloff cone angles, full width, in radians.
    pub cone: Option<[f32; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Camera {
    pub index: usize,
    pub class: String,
    /// Horizontal field of view, radians.
    pub fov: f32,
    pub focal_length_mm: Option<f32>,
    pub film_width_mm: Option<f32>,
    /// Clipping planes, when the camera clips.
    pub clip: Option<[f32; 2]>,
}

/// Photometric lights' classes, Free then Target, and each one's shape. By id: a file names classes in the
/// language of the Max that saved it.
const PHOTOMETRIC: &[((u32, u32), &str)] = &[
    ((0x3237_5fcc, 0x0b02_5cf0), "Point"),
    ((0x7820_7401, 0x357f_1d58), "Line"),
    ((0x3650_7d92, 0x105a_1a47), "Rectangle"),
    ((0x5bcc_6d42, 0x0c4f_430e), "Disc"),
    ((0x7ca9_3582, 0x1abb_6b32), "Sphere"),
    ((0x46f6_34e3, 0x0a32_7aaf), "Cylinder"),
    ((0x658d_4f97, 0x72cd_4259), "Point"),
    ((0x4507_6885, 0x4079_1449), "Line"),
    ((0x7179_4f9d, 0x70ae_52f2), "Rectangle"),
    ((0x3873_2348, 0x2017_58b3), "Disc"),
    ((0x33fc_7ae9, 0x5443_3dc5), "Sphere"),
    ((0x7c8b_5b10, 0x4bd3_3e86), "Cylinder"),
];

impl Scene {
    /// The light a node shows, if its object is a light class the reader knows.
    pub fn light(&self, node: &Node) -> Option<Light> {
        let index = self.base_object(node)?;
        let class = self.class_of(index)?;
        if class.super_class_id != LIGHT_SUPER_CLASS {
            return None;
        }
        let params = self.reference(index, 0).and_then(|b| self.param_block(b)).unwrap_or_default();
        let by_id = |id: u16| params.iter().find(|p| p.index == id);
        let float = |name: &str| self.param(index, name).map(|p| p.float());
        let color = |p: Option<&Param>| p.and_then(Param::color).map(|c| [c[0], c[1], c[2]]);
        let mut light = Light {
            index,
            class: class.name.clone(),
            kind: LightKind::Point,
            on: true,
            color: [1.0; 3],
            intensity: 1.0,
            distance: None,
            units: None,
            size: None,
            cone: None,
        };
        // Photometric lights: one class per shape, one layout (light-classes-2027). Reference 0: 1 distribution
        // (1 spotlight), 2 on, 5 filter colour, 6 intensity, 8 kelvin, 10 use kelvin, 14 its units, 18 use dimmer,
        // 19 dimmer percent. Reference 2: 0 hotspot, 1 falloff. Reference 5: 11 length, 12 width, 13 radius.
        if let Some(&(_, shape)) = PHOTOMETRIC.iter().find(|(id, _)| *id == class.class_id) {
            let block = |r: u32| self.reference(index, r).and_then(|b| self.param_block(b)).unwrap_or_default();
            let (shaped, beam) = (block(5), block(2));
            let of = |list: &[Param], id: u16, default: f32| list.iter().find(|p| p.index == id).map_or(default, Param::float);
            light.on = by_id(2).is_none_or(|p| p.int() != 0);
            light.color = color(by_id(5)).unwrap_or([1.0; 3]);
            if by_id(10).is_some_and(|p| p.int() != 0) {
                let warm = kelvin(by_id(8).map_or(3600.0, Param::float));
                light.color = [0, 1, 2].map(|k| light.color[k] * warm[k]);
            }
            let dimmer = if by_id(18).is_some_and(|p| p.int() != 0) { by_id(19).map_or(100.0, Param::float) / 100.0 } else { 1.0 };
            light.intensity = by_id(6).map_or(1500.0, Param::float) * dimmer;
            light.units = Some(5 + by_id(14).map_or(1, Param::int));
            if light.units == Some(7) {
                light.distance = by_id(13).map(Param::float);
            }
            let (length, width, radius) = (of(&shaped, 11, 0.0), of(&shaped, 12, 0.0), of(&shaped, 13, 0.0));
            (light.kind, light.size) = match shape {
                "Rectangle" => (LightKind::Rect, Some([length, width])),
                "Disc" => (LightKind::Disc, Some([radius, radius])),
                "Sphere" => (LightKind::Point, Some([radius, radius])),
                // A line light has no width, whatever radius it keeps.
                "Line" => (LightKind::Rect, Some([length, 0.0])),
                "Cylinder" => (LightKind::Rect, Some([length, 2.0 * radius])),
                _ if by_id(1).is_some_and(|p| p.int() == 1) => (LightKind::Spot, None),
                _ => (LightKind::Point, None),
            };
            if light.kind == LightKind::Spot {
                light.cone = Some([of(&beam, 0, 30.0).to_radians(), of(&beam, 1, 60.0).to_radians()]);
            }
            return Some(light);
        }
        match class.class_id {
            // The older ParamBlock: entry 0 is the colour, 1 the multiplier (lights-cameras' Omni:
            // colour 255, 220, 180 and multiplier 1.25).
            class_ids::OMNI | class_ids::TARGET_SPOT | class_ids::FREE_SPOT | class_ids::FREE_DIRECT | class_ids::TARGET_DIRECT => {
                light.color = color(by_id(0)).unwrap_or([1.0; 3]);
                light.intensity = by_id(1).map_or(1.0, Param::float);
                light.kind = match class.class_id {
                    class_ids::OMNI => LightKind::Point,
                    class_ids::TARGET_SPOT | class_ids::FREE_SPOT => LightKind::Spot,
                    _ => LightKind::Directional,
                };
                if light.kind == LightKind::Spot
                    && let (Some(hotspot), Some(falloff)) = (float("hotspot"), float("falloff"))
                {
                    light.cone = Some([hotspot.to_radians(), falloff.to_radians()]);
                }
            }
            // VRayLight entries: 0 on, 1 type (0 plane, 1 dome, 2 sphere, 3 mesh, 4 disc), 2 and 3
            // half length and half width (a sphere's or disc's radius in 2), 7 colour, 8 multiplier,
            // 38 colour temperature, 39 colour mode (1: by temperature). Evidence: lights-cameras'
            // Panel (12.5 by 7.5, multiplier 15.5, colour 255, 240, 200).
            class_ids::VRAY_LIGHT => {
                light.on = by_id(0).is_none_or(|p| p.int() != 0);
                light.color = color(by_id(7)).unwrap_or([1.0; 3]);
                if by_id(39).is_some_and(|p| p.int() == 1) {
                    light.color = kelvin(by_id(38).map_or(6500.0, Param::float));
                }
                light.intensity = by_id(8).map_or(1.0, Param::float);
                light.units = Some(self.param(index, "normalizeColor").map_or(0, |p| p.int()));
                let (half_length, half_width) = (by_id(2).map_or(0.0, Param::float), by_id(3).map_or(0.0, Param::float));
                light.kind = match by_id(1).map_or(0, Param::int) {
                    1 => LightKind::Dome,
                    2 => LightKind::Point,
                    3 => LightKind::Mesh,
                    4 => LightKind::Disc,
                    _ => LightKind::Rect,
                };
                light.size = match light.kind {
                    LightKind::Rect => Some([2.0 * half_length, 2.0 * half_width]),
                    LightKind::Point | LightKind::Disc => Some([half_length, half_length]),
                    _ => None,
                };
            }
            class_ids::VRAY_SUN => {
                light.kind = LightKind::Directional;
                light.intensity = float("intensity_multiplier").unwrap_or(1.0);
                // V-Ray's sun colour comes from its sky model; a warm white stands in for it.
                light.color = [1.0, 0.95, 0.88];
            }
            class_ids::VRAY_IES => {
                light.kind = LightKind::Ies;
                light.color = if self.param(index, "color_mode").is_some_and(|p| p.int() == 1) {
                    kelvin(float("color_temperature").unwrap_or(6500.0))
                } else {
                    color(self.param(index, "color").as_ref()).unwrap_or([1.0; 3])
                };
                light.intensity = float("power").unwrap_or(1.0);
            }
            _ => return None,
        }
        Some(light)
    }

    /// The camera a node shows, if its object is a camera class the reader knows.
    pub fn camera(&self, node: &Node) -> Option<Camera> {
        let index = self.base_object(node)?;
        let class = self.class_of(index)?;
        if class.super_class_id != CAMERA_SUPER_CLASS {
            return None;
        }
        let params = self.reference(index, 0).and_then(|b| self.param_block(b)).unwrap_or_default();
        let by_id = |id: u16| params.iter().find(|p| p.index == id).map(Param::float);
        let float = |name: &str| self.param(index, name).map(|p| p.float());
        let from_lens = |film: f32, focal: f32| 2.0 * (film / (2.0 * focal)).atan();
        let mut camera = Camera { index, class: class.name.clone(), fov: 45f32.to_radians(), focal_length_mm: None, film_width_mm: None, clip: None };
        match class.class_id {
            // The older ParamBlock: 0 the field of view in radians, 1 the target distance, 2 and 3
            // the near and far clipping planes (lights-cameras' Free: 60°).
            class_ids::FREE_CAMERA | class_ids::TARGET_CAMERA => {
                camera.fov = by_id(0)?;
                camera.clip = by_id(2).zip(by_id(3)).map(|(near, far)| [near, far]);
            }
            // The Physical camera stores no field of view. From the lens alone it is
            // 2 atan(film / 2 focal); Max narrows it further for focus breathing (lights-cameras'
            // PhysCam: 54.4° from the lens, 52.3° in Max), which is not modelled yet.
            class_ids::PHYSICAL_CAMERA => {
                let (film, focal) = (float("film_width_mm").unwrap_or(36.0), float("focal_length_mm").unwrap_or(40.0));
                camera.fov = from_lens(film, focal);
                camera.film_width_mm = Some(film);
                camera.focal_length_mm = Some(focal);
            }
            // VRayPhysicalCamera keeps the field of view it shows, in degrees, as entry 48
            // (lights-cameras' VrayCam: 38.68°, where the lens alone gives 39.6°).
            class_ids::VRAY_PHYSICAL_CAMERA => {
                let (film, focal) = (float("film_width").unwrap_or(36.0), float("focal_length").unwrap_or(40.0));
                camera.fov = by_id(48).map_or_else(|| from_lens(film, focal), f32::to_radians);
                camera.film_width_mm = Some(film);
                camera.focal_length_mm = Some(focal);
                camera.clip =
                    float("clip_near").zip(float("clip_far")).filter(|_| self.param(index, "clip_on").is_some_and(|p| p.int() != 0)).map(|(n, f)| [n, f]);
            }
            _ => return None,
        }
        Some(camera)
    }
}

/// The colour of a black body at `kelvin`, linear 0 to 1, normalised so its brightest channel is
/// 1 (Tanner Helland's fit, good to a few percent from 1,000 K to 40,000 K).
pub fn kelvin(kelvin: f32) -> [f32; 3] {
    let t = kelvin.clamp(1000.0, 40000.0) / 100.0;
    let red = if t <= 66.0 { 255.0 } else { 329.698_73 * (t - 60.0).powf(-0.133_204_76) };
    let green = if t <= 66.0 { 99.470_8 * t.ln() - 161.119_57 } else { 288.122_17 * (t - 60.0).powf(-0.075_514_85) };
    let blue = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.517_73 * (t - 10.0).ln() - 305.044_8
    };
    // The fit gives sRGB values; turn them linear.
    [red, green, blue].map(|c: f32| {
        let c = (c / 255.0).clamp(0.0, 1.0);
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    })
}
