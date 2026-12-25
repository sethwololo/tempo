//! What a card must be able to do. The console has one graphics chip and the title never asks; a
//! PC has any, so it is asked once, before anything is made, and a card that falls short is named
//! with all it lacks.

/// What a card says it can do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Features {
    /// The highest shader model, `0x66` for 6.6.
    pub shader_model: u32,
    pub binding_tier: u32,
    pub tiled_tier: u32,
    /// `10` for tier 1.0, as the API counts.
    pub mesh_tier: u32,
    /// `11` for tier 1.1.
    pub ray_tier: u32,
    pub enhanced_barriers: bool,
    /// Memory of the card's that the processor writes in place (Resizable BAR).
    pub writes_in_place: bool,
}

/// Something a card lacks that the renderer cannot do without.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lack {
    ShaderModel,
    Views,
    TiledMemory,
    MeshShaders,
    Rays,
    EnhancedBarriers,
    WritesInPlace,
}

impl Features {
    /// What this renderer needs and the card does not have, in one go.
    pub fn lacks(&self) -> Vec<Lack> {
        [
            (self.shader_model >= 0x66, Lack::ShaderModel),
            (self.binding_tier >= 3, Lack::Views),
            (self.tiled_tier >= 2, Lack::TiledMemory),
            (self.mesh_tier >= 10, Lack::MeshShaders),
            (self.ray_tier >= 11, Lack::Rays),
            (self.enhanced_barriers, Lack::EnhancedBarriers),
            (self.writes_in_place, Lack::WritesInPlace),
        ]
        .into_iter()
        .filter_map(|(has, lack)| (!has).then_some(lack))
        .collect()
    }
}

impl Lack {
    /// For the log: what is missing, and where a player can look.
    pub const fn text(self) -> &'static str {
        match self {
            Lack::ShaderModel => "shader model 6.6",
            Lack::Views => "a million views at once (resource binding tier 3)",
            Lack::TiledMemory => "memory mapped piece by piece (tiled resources tier 2)",
            Lack::MeshShaders => "mesh shaders",
            Lack::Rays => "ray tracing from any shader (DXR 1.1)",
            Lack::EnhancedBarriers => "enhanced barriers",
            Lack::WritesInPlace => {
                "card memory the processor writes in place (Resizable BAR, in the PC's firmware)"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENOUGH: Features = Features {
        shader_model: 0x66,
        binding_tier: 3,
        tiled_tier: 2,
        mesh_tier: 10,
        ray_tier: 11,
        enhanced_barriers: true,
        writes_in_place: true,
    };

    #[test]
    fn a_card_with_exactly_what_is_needed_lacks_nothing() {
        assert_eq!(ENOUGH.lacks(), []);
    }

    #[test]
    fn everything_missing_is_named_at_once() {
        assert_eq!(Features::default().lacks().len(), 7);
        let card = Features {
            ray_tier: 10,
            writes_in_place: false,
            ..ENOUGH
        };
        assert_eq!(card.lacks(), [Lack::Rays, Lack::WritesInPlace]);
    }
}
