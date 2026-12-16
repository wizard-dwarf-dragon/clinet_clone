//! The rendering interface: the calls the game makes to have its world drawn.
//!
//! The game holds a [`Renderer`] and calls it; it never knows which engine is behind it. Each
//! engine has an adapter that implements [`Renderer`] by translating every call into that engine's
//! own work (the Adapter pattern): Bevy's adapter today (`bevy-adapter`), our own engine's later.
//! The calls carry the records of `render-records`, in general terms, with no engine and no game
//! words in them.
//!
//! [`Counting`] wraps any renderer, counts every call by kind, and passes it on unchanged, so a
//! program can see how many calls went through the interface without the game or the adapter
//! knowing.

use render_records::{FrameLight, LightTable, SkySource};

/// The rendering interface. Every engine's adapter implements it; the game calls only this.
///
/// The frame's light comes in two calls because it is known in two parts. The sky (its light, the
/// sun and the moon) is known early in the frame, and much of the frame depends on it: the
/// shadow's direction, the sky itself, the clouds, the water. The rest (fog, every point light) is
/// known only once the frame's lights are gathered, late in the frame. [`Renderer::submit_light`]
/// carries the same sky, sun and moon as the same frame's [`Renderer::submit_sky`]: the game
/// describes both from one sky. So an adapter whose engine wants the light once a frame may use
/// [`Renderer::submit_light`] alone.
pub trait Renderer {
    /// The sky's light for this frame, known early in the frame: the sky's own light (linear RGB),
    /// the sun and the moon. Everything drawn this frame that depends on the sky sees these.
    fn submit_sky(&mut self, sky: [f32; 3], sun: SkySource, moon: SkySource);

    /// The whole of this frame's light: the frame's light shared by every surface, and every point
    /// light, nearest the camera first. Its sky, sun and moon are those of this frame's
    /// [`Renderer::submit_sky`].
    fn submit_light(&mut self, light: FrameLight, lights: LightTable);
}

/// How many calls of each kind went through a [`Counting`] renderer since it was made. The numbers
/// wrap around past their largest value; compare them only for equality.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CallCounts {
    /// Calls to [`Renderer::submit_sky`].
    pub submit_sky: u64,
    /// Calls to [`Renderer::submit_light`].
    pub submit_light: u64,
}

/// A renderer that counts every call by kind and passes it to the renderer it wraps, unchanged.
///
/// DO NOT REMOVE: nothing reads the counts yet, on purpose. The counter is part of our design (the
/// calls must add up); a check that reads them comes later.
pub struct Counting<R> {
    inner: R,
    counts: CallCounts,
}

impl<R: Renderer> Counting<R> {
    /// Wraps `inner`; every count starts at zero.
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            counts: CallCounts::default(),
        }
    }

    /// The calls passed on so far, by kind.
    pub fn counts(&self) -> CallCounts {
        self.counts
    }
}

impl<R: Renderer> Renderer for Counting<R> {
    fn submit_sky(&mut self, sky: [f32; 3], sun: SkySource, moon: SkySource) {
        self.counts.submit_sky = self.counts.submit_sky.wrapping_add(1);
        self.inner.submit_sky(sky, sun, moon);
    }

    fn submit_light(&mut self, light: FrameLight, lights: LightTable) {
        self.counts.submit_light = self.counts.submit_light.wrapping_add(1);
        self.inner.submit_light(light, lights);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A renderer that remembers what it was handed, to check that [`Counting`] passes calls on.
    #[derive(Default)]
    struct Remembers {
        sky: Option<[f32; 3]>,
        light: Option<FrameLight>,
    }

    impl Renderer for Remembers {
        fn submit_sky(&mut self, sky: [f32; 3], _sun: SkySource, _moon: SkySource) {
            self.sky = Some(sky);
        }

        fn submit_light(&mut self, light: FrameLight, _lights: LightTable) {
            self.light = Some(light);
        }
    }

    #[test]
    fn counting_counts_each_kind_and_passes_every_call_on_unchanged() {
        let mut r = Counting::new(Remembers::default());
        let light = FrameLight {
            far_clip: 500.0,
            ..FrameLight::default()
        };
        r.submit_sky([0.1, 0.2, 0.3], SkySource::default(), SkySource::default());
        r.submit_light(light, LightTable::default());
        r.submit_light(light, LightTable::default());
        assert_eq!(
            r.counts(),
            CallCounts {
                submit_sky: 1,
                submit_light: 2
            }
        );
        assert_eq!(r.inner.sky, Some([0.1, 0.2, 0.3]));
        assert_eq!(r.inner.light, Some(light));
    }
}
