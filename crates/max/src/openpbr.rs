//! Every material as one description: the OpenPBR surface (OpenPBR 1.1's inputs, as 3ds Max's own
//! OpenPBR Material and MuTracer name them), each input a value and, where one is wired, a map. 3ds
//! Max's OpenPBR Material reads across one for one; Physical Material, VRayMtl and Standard are mapped
//! onto it. The mappings are the closest the two models allow, not measured renders, except where a
//! comment says. Evidence for the reading: a scene of OpenPBR materials saved by Max 2027.

use crate::assets::Asset;
use crate::materials::Texture;
use crate::scene::Scene;

/// Normal Bump and VRayNormalMap.
const NORMAL_MAPS: &[(u32, u32)] = &[(0x243e_22c6, 0x63f6_a014), (0x71fa_6e51, 0x7205_7c2f)];

/// OpenPBR's inputs. Colours are the numbers Max's material holds, 0 to 1, as Max shows them; what colour space they
/// mean is the reader's assumption to make (`packages/three` takes them as sRGB).
#[derive(Debug, Clone, PartialEq)]
pub struct OpenPbr {
    pub base_weight: f32,
    pub base_color: [f32; 3],
    pub base_metalness: f32,
    pub base_diffuse_roughness: f32,
    pub specular_weight: f32,
    pub specular_color: [f32; 3],
    pub specular_roughness: f32,
    pub specular_roughness_anisotropy: f32,
    pub specular_ior: f32,
    pub transmission_weight: f32,
    pub transmission_color: [f32; 3],
    pub transmission_depth: f32,
    pub transmission_scatter: [f32; 3],
    pub transmission_scatter_anisotropy: f32,
    pub transmission_dispersion_scale: f32,
    pub transmission_dispersion_abbe_number: f32,
    pub subsurface_weight: f32,
    pub subsurface_color: [f32; 3],
    pub subsurface_radius: f32,
    pub subsurface_radius_scale: [f32; 3],
    pub subsurface_scatter_anisotropy: f32,
    pub coat_weight: f32,
    pub coat_color: [f32; 3],
    pub coat_roughness: f32,
    pub coat_roughness_anisotropy: f32,
    pub coat_ior: f32,
    pub coat_darkening: f32,
    pub fuzz_weight: f32,
    pub fuzz_color: [f32; 3],
    pub fuzz_roughness: f32,
    /// Emission's colour, and its luminance in nits; Max's weight is folded into the luminance.
    pub emission_color: [f32; 3],
    pub emission_luminance: f32,
    pub thin_film_weight: f32,
    /// In micrometres.
    pub thin_film_thickness: f32,
    pub thin_film_ior: f32,
    pub geometry_opacity: f32,
    pub geometry_thin_walled: bool,
    /// The maps wired in, by OpenPBR's input name (`base_color`, `specular_roughness`, `geometry_normal`…);
    /// a bump map under `geometry_bump`.
    pub maps: Vec<(&'static str, Texture)>,
}

impl Default for OpenPbr {
    /// OpenPBR's defaults, as a new OpenPBR Material has them (read back from 3ds Max 2027).
    fn default() -> Self {
        OpenPbr {
            base_weight: 1.0,
            base_color: [0.8; 3],
            base_metalness: 0.0,
            base_diffuse_roughness: 0.0,
            specular_weight: 1.0,
            specular_color: [1.0; 3],
            specular_roughness: 0.3,
            specular_roughness_anisotropy: 0.0,
            specular_ior: 1.5,
            transmission_weight: 0.0,
            transmission_color: [1.0; 3],
            transmission_depth: 0.0,
            transmission_scatter: [0.0; 3],
            transmission_scatter_anisotropy: 0.0,
            transmission_dispersion_scale: 0.0,
            transmission_dispersion_abbe_number: 20.0,
            subsurface_weight: 0.0,
            subsurface_color: [0.8; 3],
            subsurface_radius: 1.0,
            subsurface_radius_scale: [1.0, 0.5, 0.25],
            subsurface_scatter_anisotropy: 0.0,
            coat_weight: 0.0,
            coat_color: [1.0; 3],
            coat_roughness: 0.0,
            coat_roughness_anisotropy: 0.0,
            coat_ior: 1.6,
            coat_darkening: 1.0,
            fuzz_weight: 0.0,
            fuzz_color: [1.0; 3],
            fuzz_roughness: 0.5,
            emission_color: [1.0; 3],
            emission_luminance: 0.0,
            thin_film_weight: 0.0,
            thin_film_thickness: 0.5,
            thin_film_ior: 1.4,
            geometry_opacity: 1.0,
            geometry_thin_walled: false,
            maps: Vec::new(),
        }
    }
}

fn luminance([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Fresnel reflectance at normal incidence for an index of refraction.
fn f0(ior: f32) -> f32 {
    let r = (ior - 1.0) / (ior + 1.0);
    r * r
}

impl Scene {
    fn rgb(&self, index: usize, name: &str) -> Option<[f32; 3]> {
        self.param(index, name).and_then(|p| p.color()).map(|c| [c[0], c[1], c[2]])
    }

    /// The maps wired in: each `(property, input)` with a map there, the property's own `_on` switch not off.
    fn wired(&self, index: usize, assets: &[Asset], maps: &[(&str, &'static str)]) -> Vec<(&'static str, Texture)> {
        let mut out = Vec::new();
        for &(property, input) in maps {
            let Some(map) = self.live_map(index, property) else { continue };
            let mut texture = self.texture(map, assets);
            // V-Ray's strength is a percentage beside each map, a Physical Material's bump its own number.
            if let Some(percent) = self.param(index, &format!("{property}_multiplier")) {
                texture.amount = percent.float() / 100.0;
            } else if property == "bump_map"
                && let Some(amount) = self.param(index, "bump_map_amt")
            {
                texture.amount = amount.float();
            }
            // A normal map in a bump slot is directions, not heights.
            let normals = self.class_of(map).is_some_and(|c| NORMAL_MAPS.contains(&c.class_id));
            out.push((if normals && input == "geometry_bump" { "geometry_normal" } else { input }, texture));
        }
        out
    }

    /// A map in `property`, unless switched off beside it.
    fn live_map(&self, index: usize, property: &str) -> Option<usize> {
        let off = self.param(index, &format!("{property}_on")).is_some_and(|p| p.int() == 0);
        if off { None } else { self.map(index, property) }
    }

    /// 3ds Max's OpenPBR Material: its inputs are OpenPBR's, by the same names.
    pub(crate) fn read_openpbr(&self, index: usize, assets: &[Asset]) -> OpenPbr {
        let d = OpenPbr::default();
        let f = |name: &str, v: f32| self.param(index, name).map_or(v, |p| p.float());
        let c = |name: &str, v: [f32; 3]| self.rgb(index, name).unwrap_or(v);
        let emission_weight = f("emission_weight", 0.0);
        OpenPbr {
            base_weight: f("base_weight", d.base_weight),
            base_color: c("base_color", d.base_color),
            base_metalness: f("base_metalness", d.base_metalness),
            base_diffuse_roughness: f("base_diffuse_roughness", d.base_diffuse_roughness),
            specular_weight: f("specular_weight", d.specular_weight),
            specular_color: c("specular_color", d.specular_color),
            specular_roughness: f("specular_roughness", d.specular_roughness),
            specular_roughness_anisotropy: f("specular_roughness_anisotropy", d.specular_roughness_anisotropy),
            specular_ior: f("specular_ior", d.specular_ior),
            transmission_weight: f("transmission_weight", d.transmission_weight),
            transmission_color: c("transmission_color", d.transmission_color),
            transmission_depth: f("transmission_depth", d.transmission_depth),
            transmission_scatter: c("transmission_scatter", d.transmission_scatter),
            transmission_scatter_anisotropy: f("transmission_scatter_anisotropy", d.transmission_scatter_anisotropy),
            transmission_dispersion_scale: f("transmission_dispersion_scale", d.transmission_dispersion_scale),
            transmission_dispersion_abbe_number: f("transmission_dispersion_abbe_number", d.transmission_dispersion_abbe_number),
            subsurface_weight: f("subsurface_weight", d.subsurface_weight),
            subsurface_color: c("subsurface_color", d.subsurface_color),
            subsurface_radius: f("subsurface_radius", d.subsurface_radius),
            subsurface_radius_scale: c("subsurface_radius_scale", d.subsurface_radius_scale),
            subsurface_scatter_anisotropy: f("subsurface_scatter_anisotropy", d.subsurface_scatter_anisotropy),
            coat_weight: f("coat_weight", d.coat_weight),
            coat_color: c("coat_color", d.coat_color),
            coat_roughness: f("coat_roughness", d.coat_roughness),
            coat_roughness_anisotropy: f("coat_roughness_anisotropy", d.coat_roughness_anisotropy),
            coat_ior: f("coat_ior", d.coat_ior),
            coat_darkening: f("coat_darkening", d.coat_darkening),
            fuzz_weight: f("fuzz_weight", d.fuzz_weight),
            fuzz_color: c("fuzz_color", d.fuzz_color),
            fuzz_roughness: f("fuzz_roughness", d.fuzz_roughness),
            emission_color: c("emission_color", d.emission_color),
            emission_luminance: f("emission_luminance", 1000.0) * emission_weight,
            thin_film_weight: f("thin_film_weight", d.thin_film_weight),
            thin_film_thickness: f("thin_film_thickness", d.thin_film_thickness),
            thin_film_ior: f("thin_film_ior", d.thin_film_ior),
            // Max's material has no opacity value, only the map (`geometry_opacity_map`).
            geometry_opacity: 1.0,
            geometry_thin_walled: self.param(index, "geometry_thin_walled").is_some_and(|p| p.int() != 0),
            maps: self.wired(
                index,
                assets,
                &[
                    ("base_weight_map", "base_weight"),
                    ("base_color_map", "base_color"),
                    ("base_metalness_map", "base_metalness"),
                    ("base_diffuse_roughness_map", "base_diffuse_roughness"),
                    ("specular_weight_map", "specular_weight"),
                    ("specular_color_map", "specular_color"),
                    ("specular_roughness_map", "specular_roughness"),
                    ("specular_roughness_anisotropy_map", "specular_roughness_anisotropy"),
                    ("specular_ior_map", "specular_ior"),
                    ("transmission_weight_map", "transmission_weight"),
                    ("transmission_color_map", "transmission_color"),
                    ("subsurface_weight_map", "subsurface_weight"),
                    ("subsurface_color_map", "subsurface_color"),
                    ("coat_weight_map", "coat_weight"),
                    ("coat_color_map", "coat_color"),
                    ("coat_roughness_map", "coat_roughness"),
                    ("fuzz_weight_map", "fuzz_weight"),
                    ("fuzz_color_map", "fuzz_color"),
                    ("fuzz_roughness_map", "fuzz_roughness"),
                    ("emission_weight_map", "emission_weight"),
                    ("emission_color_map", "emission_color"),
                    ("thin_film_weight_map", "thin_film_weight"),
                    ("thin_film_thickness_map", "thin_film_thickness"),
                    ("bump_map", "geometry_bump"),
                    ("geometry_normal_map", "geometry_normal"),
                    ("coat_bump_map", "geometry_coat_bump"),
                    ("geometry_coat_normal_map", "geometry_coat_normal"),
                    ("displacement_map", "displacement"),
                    ("geometry_opacity_map", "geometry_opacity"),
                ],
            ),
        }
    }

    /// Physical Material: the same layers under other names. Transparency is transmission, Coating the
    /// coat, Sheen the fuzz, Reflectivity the specular weight; roughness may be stored inverted.
    pub(crate) fn openpbr_from_physical(&self, index: usize, assets: &[Asset]) -> OpenPbr {
        let f = |name: &str, v: f32| self.param(index, name).map_or(v, |p| p.float());
        let c = |name: &str, v: [f32; 3]| self.rgb(index, name).unwrap_or(v);
        let on = |name: &str| self.param(index, name).is_some_and(|p| p.int() != 0);
        let roughness = |value: f32, inverted: bool| if inverted { 1.0 - value } else { value };
        let emission = f("emission", 0.0);
        OpenPbr {
            base_weight: f("base_weight", 1.0),
            base_color: c("base_color", [0.5; 3]),
            base_metalness: f("metalness", 0.0),
            base_diffuse_roughness: f("diff_roughness", 0.0),
            specular_weight: f("reflectivity", 1.0),
            specular_color: c("refl_color", [1.0; 3]),
            specular_roughness: roughness(f("roughness", 0.0), on("roughness_inv")),
            specular_roughness_anisotropy: (1.0 - f("anisotropy", 1.0).clamp(0.0, 1.0)).clamp(0.0, 1.0),
            specular_ior: f("trans_ior", 1.52),
            transmission_weight: f("transparency", 0.0),
            transmission_color: c("trans_color", [1.0; 3]),
            transmission_depth: f("trans_depth", 0.0),
            transmission_scatter: c("trans_scatter_color", [0.0; 3]),
            transmission_scatter_anisotropy: f("trans_scatter_aniso", 0.0),
            transmission_dispersion_scale: if f("dispersion", 0.0) > 0.0 { 1.0 } else { 0.0 },
            transmission_dispersion_abbe_number: f("dispersion", 20.0).max(1.0),
            subsurface_weight: f("scattering", 0.0),
            subsurface_color: c("sss_color", [0.8; 3]),
            subsurface_radius: f("sss_depth", 1.0) * f("sss_scale", 1.0),
            subsurface_radius_scale: c("sss_scatter_color", [1.0, 0.5, 0.25]),
            subsurface_scatter_anisotropy: 0.0,
            coat_weight: f("coating", 0.0),
            coat_color: c("coat_color", [1.0; 3]),
            coat_roughness: roughness(f("coat_roughness", 0.0), on("coat_roughness_inv")),
            coat_roughness_anisotropy: (1.0 - f("coat_anisotropy", 1.0).clamp(0.0, 1.0)).clamp(0.0, 1.0),
            coat_ior: f("coat_ior", 1.52),
            coat_darkening: f("coat_affect_color", 0.5),
            fuzz_weight: f("sheen", 0.0),
            fuzz_color: c("sheen_color", [1.0; 3]),
            fuzz_roughness: f("sheen_roughness", 0.3),
            emission_color: c("emit_color", [1.0; 3]),
            emission_luminance: f("emit_luminance", 1500.0) * emission,
            thin_film_weight: f("thin_film", 0.0),
            // Max's is in nanometres, OpenPBR's in micrometres.
            thin_film_thickness: f("thin_film_thickness", 500.0) / 1000.0,
            thin_film_ior: f("thin_film_ior", 1.3),
            geometry_opacity: 1.0,
            geometry_thin_walled: on("thin_walled"),
            maps: self.wired(
                index,
                assets,
                &[
                    ("base_weight_map", "base_weight"),
                    ("base_color_map", "base_color"),
                    ("reflectivity_map", "specular_weight"),
                    ("refl_color_map", "specular_color"),
                    ("roughness_map", if on("roughness_inv") { "specular_glossiness" } else { "specular_roughness" }),
                    ("metalness_map", "base_metalness"),
                    ("diff_rough_map", "base_diffuse_roughness"),
                    ("anisotropy_map", "specular_roughness_anisotropy"),
                    ("transparency_map", "transmission_weight"),
                    ("trans_color_map", "transmission_color"),
                    ("scattering_map", "subsurface_weight"),
                    ("sss_color_map", "subsurface_color"),
                    ("emission_map", "emission_weight"),
                    ("emit_color_map", "emission_color"),
                    ("coat_map", "coat_weight"),
                    ("coat_color_map", "coat_color"),
                    ("coat_rough_map", "coat_roughness"),
                    ("sheen_map", "fuzz_weight"),
                    ("sheen_color_map", "fuzz_color"),
                    ("sheen_rough_map", "fuzz_roughness"),
                    ("thin_film_map", "thin_film_thickness"),
                    ("bump_map", "geometry_bump"),
                    ("coat_bump_map", "geometry_coat_bump"),
                    ("displacement_map", "displacement"),
                    ("cutout_map", "geometry_opacity"),
                ],
            ),
        }
    }

    /// VRayMtl: Reflection's colour is how much it reflects, with its IOR or as it stands when Fresnel
    /// is off; Refraction is transmission, its fog the depth and colour; Sheen is fuzz, Coat the coat.
    /// V-Ray's glossiness is one minus roughness.
    pub(crate) fn openpbr_from_vray(&self, index: usize, assets: &[Asset]) -> OpenPbr {
        let f = |name: &str, v: f32| self.param(index, name).map_or(v, |p| p.float());
        let c = |name: &str, v: [f32; 3]| self.rgb(index, name).unwrap_or(v);
        let on = |name: &str, v: bool| self.param(index, name).map_or(v, |p| p.int() != 0);
        let reflection = c("Reflection", [0.0; 3]);
        let tinted = reflection[0].max(reflection[1]).max(reflection[2]);
        // A map decides the strength where it is wired, whatever colour lies under it.
        let strength = if tinted < 0.02 && self.live_map(index, "texmap_reflection").is_some() { 1.0 } else { tinted };
        let tint = if tinted > 0.0 { reflection.map(|v| v / tinted) } else { [1.0; 3] };
        let uses_roughness = on("brdf_useRoughness", false);
        let glossiness = f("reflection_glossiness", 1.0);
        let fresnel = on("reflection_fresnel", true);
        let lock_ior = on("reflection_lockIOR", true);
        let refraction_ior = f("refraction_ior", 1.6);
        let mut ior = if lock_ior { refraction_ior } else { f("reflection_ior", 1.6) };
        // Fresnel off: the reflection is the colour at every angle. The IOR whose head-on reflectance
        // is that strength comes closest.
        if !fresnel {
            let s = strength.clamp(0.0, 0.99).sqrt();
            ior = (1.0 + s) / (1.0 - s).max(1e-3);
        }
        let refraction = c("Refraction", [0.0; 3]);
        let clear = refraction[0].max(refraction[1]).max(refraction[2]);
        let transmission = if clear < 0.02 && self.live_map(index, "texmap_refraction").is_some() { 1.0 } else { clear };
        let refraction_tint = if clear > 0.0 { refraction.map(|v| v / clear) } else { [1.0; 3] };
        let fog = c("refraction_fogColor", [1.0; 3]);
        // White fog absorbs nothing, so there is no depth to speak of, only the Refraction colour's tint.
        let fogged = fog[0].min(fog[1]).min(fog[2]) < 0.999;
        let fog_multiplier = f("refraction_fogMult", 1.0);
        let fog_depth = f("refraction_fogDepth", 1.0);
        let self_illumination = c("selfIllumination", [0.0; 3]);
        // A map decides the colour where it is wired, whatever lies under it.
        let lit =
            if luminance(self_illumination) < 1e-4 && self.live_map(index, "texmap_self_illumination").is_some() { 1.0 } else { luminance(self_illumination) };
        let glow = lit * f("selfIllumination_multiplier", 1.0);
        let translucent = self.param(index, "translucency_on").map_or(0, |p| p.int()) != 0;
        let amount = |name: &str, v: f32| f(name, v);
        OpenPbr {
            base_weight: 1.0,
            base_color: c("Diffuse", [0.5; 3]),
            base_metalness: f("reflection_metalness", 0.0),
            base_diffuse_roughness: f("diffuse_roughness", 0.0),
            // With no reflection colour the surface has no specular at all, whatever its glossiness.
            specular_weight: if strength < 0.02 { 0.0 } else { (f("reflection_weight", 1.0) * if fresnel { strength } else { 1.0 }).clamp(0.0, 1.0) },
            specular_color: tint,
            specular_roughness: if strength < 0.02 {
                1.0
            } else if uses_roughness {
                glossiness.clamp(0.0, 1.0)
            } else {
                (1.0 - glossiness).clamp(0.0, 1.0)
            },
            specular_roughness_anisotropy: f("anisotropy", 0.0).abs().min(1.0),
            specular_ior: ior.clamp(1.0, 10.0),
            transmission_weight: transmission.clamp(0.0, 1.0),
            transmission_color: if fogged && fog_multiplier > 0.0 { [0, 1, 2].map(|k| refraction_tint[k] * fog[k]) } else { refraction_tint },
            transmission_depth: if fogged && fog_multiplier > 0.0 { fog_depth / fog_multiplier } else { 0.0 },
            transmission_scatter: [0.0; 3],
            transmission_scatter_anisotropy: 0.0,
            transmission_dispersion_scale: if self.param(index, "refraction_dispersion_on").is_some_and(|p| p.int() != 0) { 1.0 } else { 0.0 },
            transmission_dispersion_abbe_number: f("refraction_dispersion", 50.0).max(1.0),
            subsurface_weight: if translucent { amount("translucency_amount", 1.0).clamp(0.0, 1.0) } else { 0.0 },
            subsurface_color: c("translucency_color", [1.0; 3]),
            subsurface_radius: f("translucency_thickness", 1.0).min(1e6),
            subsurface_radius_scale: [1.0, 1.0, 1.0],
            subsurface_scatter_anisotropy: f("translucency_scatterCoeff", 0.0).clamp(0.0, 1.0),
            coat_weight: f("coat_amount", 0.0),
            coat_color: c("coat_color", [1.0; 3]),
            coat_roughness: (1.0 - f("coat_glossiness", 1.0)).clamp(0.0, 1.0),
            coat_roughness_anisotropy: f("coat_anisotropy", 0.0).abs().min(1.0),
            coat_ior: f("coat_ior", 1.6),
            coat_darkening: f("coat_darkening", 1.0),
            fuzz_weight: luminance(c("sheen_color", [0.0; 3])).min(1.0),
            fuzz_color: {
                let sheen = c("sheen_color", [0.0; 3]);
                let top = sheen[0].max(sheen[1]).max(sheen[2]);
                if top > 0.0 { sheen.map(|v| v / top) } else { [1.0; 3] }
            },
            fuzz_roughness: (1.0 - f("sheen_glossiness", 0.8)).clamp(0.0, 1.0),
            emission_color: {
                let top = self_illumination[0].max(self_illumination[1]).max(self_illumination[2]);
                if top > 0.0 { self_illumination.map(|v| v / top) } else { [1.0; 3] }
            },
            // A self-illumination of 1 is scene white, taken as OpenPBR's reference of 1000 nits.
            emission_luminance: glow * 1000.0,
            thin_film_weight: if self.param(index, "thinFilm_on").is_some_and(|p| p.int() != 0) { 1.0 } else { 0.0 },
            // V-Ray's in nanometres.
            thin_film_thickness: f("thinFilm_thickness_max", 400.0) / 1000.0,
            thin_film_ior: f("thinFilm_ior", 1.47),
            geometry_opacity: 1.0,
            geometry_thin_walled: on("refraction_thinWalled", false),
            maps: self.wired(
                index,
                assets,
                &[
                    ("texmap_diffuse", "base_color"),
                    ("texmap_reflection", "specular_color"),
                    ("texmap_reflectionGlossiness", if uses_roughness { "specular_roughness" } else { "specular_glossiness" }),
                    ("texmap_roughness", "base_diffuse_roughness"),
                    ("texmap_refraction", "transmission_color"),
                    ("texmap_reflectionIOR", "specular_ior"),
                    ("texmap_anisotropy", "specular_roughness_anisotropy"),
                    ("texmap_self_illumination", "emission_color"),
                    ("texmap_bump", "geometry_bump"),
                    ("texmap_displacement", "displacement"),
                    ("texmap_opacity", "geometry_opacity"),
                ],
            ),
        }
    }
}

impl Scene {
    /// Corona's material (CoronaMtl, called CoronaLegacyMtl since Corona 10), read with the parameter ids batch
    /// Max 2025 gives it (Corona is installed there): each colour times its level. Glossiness is one minus roughness;
    /// Refraction's level is the transmission weight, its colour the tint, and an absorption distance gives the
    /// depth and colour; Translucency and SSS as subsurface; Opacity as geometry opacity.
    pub(crate) fn openpbr_from_corona(&self, index: usize, assets: &[Asset]) -> OpenPbr {
        let f = |name: &str, v: f32| self.param(index, name).map_or(v, |p| p.float());
        let c = |name: &str, v: [f32; 3]| self.rgb(index, name).unwrap_or(v);
        let on = |name: &str, v: bool| self.param(index, name).map_or(v, |p| p.int() != 0);
        let reflect = c("colorReflect", [1.0; 3]);
        let top = |v: [f32; 3]| v[0].max(v[1]).max(v[2]);
        let tint = |v: [f32; 3]| if top(v) > 0.0 { v.map(|x| x / top(v)) } else { [1.0; 3] };
        let refract = c("colorRefract", [1.0; 3]);
        let absorption = f("absorptionDistance", 0.0);
        let glow = c("colorSelfIllum", [1.0; 3]);
        let sss = f("levelSss", 0.0);
        let translucency = f("levelTranslucency", 0.0);
        // Each map with its switch and its strength, as Corona names them.
        let wired = [
            ("texmapDiffuse", "texmapOnDiffuse", "mapAmountDiffuse", "base_color"),
            ("texmapReflect", "texmapOnReflect", "mapamountReflect", "specular_weight"),
            ("texmapReflectGlossiness", "texmapOnReflectGlossiness", "mapamountReflectGlossiness", "specular_glossiness"),
            ("texmapRefract", "texmapOnRefract", "mapamountRefract", "transmission_weight"),
            ("texmapOpacity", "texmapOnOpacity", "mapamountOpacity", "geometry_opacity"),
            ("texmapBump", "texmapOnBump", "mapamountBump", "geometry_bump"),
            ("texmapSelfIllum", "texmapOnSelfIllum", "mapamountSelfIllum", "emission_color"),
            ("texmapReflectAnisotropy", "texmapOnAnisotropy", "mapamountAnisotropy", "specular_roughness_anisotropy"),
            ("texmapDisplace", "texmapOnDisplacement", "", "displacement"),
        ];
        let mut maps = Vec::new();
        for (property, switch, amount, input) in wired {
            if !on(switch, true) {
                continue;
            }
            let Some(map) = self.map(index, property) else { continue };
            let mut texture = self.texture(map, assets);
            if let Some(p) = self.param(index, amount) {
                // Bump's strength is a plain number; the others are percentages.
                texture.amount = if amount == "mapamountBump" { p.float() } else { p.float() / 100.0 };
            }
            let normals = self.class_of(map).is_some_and(|c| NORMAL_MAPS.contains(&c.class_id));
            maps.push((if normals && input == "geometry_bump" { "geometry_normal" } else { input }, texture));
        }
        let mapped = |input: &str| maps.iter().any(|(i, _)| *i == input);
        OpenPbr {
            base_weight: f("levelDiffuse", 1.0).clamp(0.0, 1.0),
            base_color: c("colorDiffuse", [0.5; 3]),
            specular_weight: if mapped("specular_weight") { 1.0 } else { (f("levelReflect", 0.0) * top(reflect)).clamp(0.0, 1.0) },
            specular_color: tint(reflect),
            specular_roughness: (1.0 - f("reflectGlossiness", 1.0)).clamp(0.0, 1.0),
            specular_roughness_anisotropy: f("anisotropy", 0.0).abs().min(1.0),
            specular_ior: f("fresnelIor", 1.52).clamp(1.0, 10.0),
            transmission_weight: if mapped("transmission_weight") { 1.0 } else { (f("levelRefract", 0.0) * top(refract)).clamp(0.0, 1.0) },
            transmission_color: if absorption > 0.0 { [0, 1, 2].map(|k| tint(refract)[k] * c("absorptionColor", [1.0; 3])[k]) } else { tint(refract) },
            transmission_depth: absorption.max(0.0),
            transmission_dispersion_scale: if on("refractDispersionEnable", false) { 1.0 } else { 0.0 },
            transmission_dispersion_abbe_number: f("refractDispersion", 40.0).max(1.0),
            subsurface_weight: sss.max(translucency).clamp(0.0, 1.0),
            subsurface_color: if sss >= translucency { c("sssScatterColor", [1.0; 3]) } else { c("colorTranslucency", [1.0; 3]) },
            subsurface_radius: f("sssRadius", 1.0),
            emission_color: tint(glow),
            emission_luminance: if mapped("emission_color") && f("levelSelfIllum", 0.0) > 0.0 {
                f("levelSelfIllum", 0.0) * 1000.0
            } else {
                f("levelSelfIllum", 0.0) * top(glow) * 1000.0
            },
            geometry_opacity: (f("levelOpacity", 1.0) * top(c("colorOpacity", [1.0; 3]))).clamp(0.0, 1.0),
            geometry_thin_walled: on("thin", false),
            maps,
            ..OpenPbr::default()
        }
    }
}

/// A plainer description folded down to OpenPBR, for Standard and anything read only as colour,
/// roughness and metalness.
pub(crate) fn openpbr_from_plain(color: [f32; 3], roughness: f32, metalness: f32, opacity: f32, emissive: [f32; 3]) -> OpenPbr {
    let top = emissive[0].max(emissive[1]).max(emissive[2]);
    OpenPbr {
        base_color: color,
        base_metalness: metalness,
        specular_roughness: roughness,
        // Transparency in these is see-through without bending light.
        geometry_opacity: opacity,
        emission_color: if top > 0.0 { emissive.map(|v| v / top) } else { [1.0; 3] },
        emission_luminance: top * 1000.0,
        ..OpenPbr::default()
    }
}

/// How much a head-on view reflects at this surface, for code that wants one number.
#[allow(dead_code)]
pub(crate) fn head_on(pbr: &OpenPbr) -> f32 {
    f0(pbr.specular_ior) * pbr.specular_weight
}
