//! Playing through the volumes of a 4D image (`Space`, `<`, `>`).

use super::*;

/// Playing through the volumes of a 4D image.
pub struct Playback {
    /// Playing through the volumes (Space), if on.
    pub run: Option<Play>,
    /// Playback rate, volumes per second: negative plays backward (`<` / `>`, `--fps`).
    pub fps: f64,
}

/// Playback through the volumes of a 4D image (Space): the next volume comes up every `App::play_interval`,
/// looping back to the first after the last. [`App::tick`] steps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Play {
    /// When the next volume is due.
    pub next: web_time::Instant,
}

/// Volumes per second playback starts at (`--fps`).
pub const PLAY_FPS: f64 = 5.0;
/// The speeds `<` / `>` step through (volumes per second), each one way or the other: from the fastest backward,
/// through the slowest either way, to the fastest forward.
pub const PLAY_RATES: &[f64] = &[0.5, 1.0, 2.0, 3.0, 5.0, 8.0, 12.0, 20.0, 30.0];
/// Slowest and fastest speed `--fps` takes (either way).
pub const PLAY_FPS_RANGE: (f64, f64) = (0.1, 60.0);

/// [`PLAY_RATES`] as signed rates, backward (negative) then forward, slowest backward to fastest forward.
fn play_ladder() -> impl DoubleEndedIterator<Item = f64> {
    PLAY_RATES.iter().rev().map(|r| -r).chain(PLAY_RATES.iter().copied())
}

/// The fastest rate of [`PLAY_RATES`].
pub fn play_max() -> f64 {
    PLAY_RATES[PLAY_RATES.len() - 1]
}

impl App {
    /// How long until playback shows the next volume, if it is playing.
    pub fn play_wait(&self, now: web_time::Instant) -> Option<std::time::Duration> {
        self.playback.run.map(|p| p.next.saturating_duration_since(now))
    }

    /// The time between volumes when playing.
    pub fn play_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(1.0 / self.playback.fps.abs().clamp(PLAY_FPS_RANGE.0, PLAY_FPS_RANGE.1))
    }

    /// Whether there is something to play through: the selected 4D layer, or a 4D base (what ←→ step).
    pub fn can_play(&self) -> bool {
        self.vol.as_ref().is_some_and(|v| v.nt > 1) || self.sel_4d_layer().is_some()
    }

    /// Space: start playing through the volumes (the first step after one interval, so the volume shown now is
    /// shown for as long as the others), or stop.
    pub fn toggle_play(&mut self) {
        self.playback.run = match self.playback.run {
            Some(_) => None,
            None if self.can_play() => Some(Play { next: web_time::Instant::now() + self.play_interval() }),
            None => None,
        };
    }

    /// `>` / `<`: the next rate of the signed ladder of [`PLAY_RATES`] toward forward (`d > 0`) or backward, clamped
    /// to the ends. Forward playback slows down, then turns round past the slowest rate and speeds up backward; and
    /// back again the other way.
    pub(super) fn play_speed(&mut self, d: i32) {
        let f = self.playback.fps;
        let to = if d > 0 {
            play_ladder().find(|&r| r > f + 1e-9).unwrap_or(f.max(play_max()))
        } else {
            play_ladder().rev().find(|&r| r < f - 1e-9).unwrap_or(f.min(-play_max()))
        };
        self.playback.fps = to;
        if self.playback.run.is_some() {
            self.playback.run = Some(Play { next: web_time::Instant::now() + self.play_interval() });
        }
    }

    /// Playback's step, `d` (±1) volumes on in what ←→ step (the selected 4D layer, else the base), wrapping round
    /// from the last volume to the first (or, backward, from the first to the last).
    pub(super) fn advance_volume(&mut self, d: isize) {
        let wrap = |t: usize, nt: usize| (t as isize + d).rem_euclid(nt as isize) as usize;
        let base_nt = self.vol.as_ref().map_or(1, |v| v.nt);
        let t = self.nav.t;
        if let Some(i) = self.sel_4d_layer()
            && let Some(l) = self.stack.layers.get_mut(i)
        {
            let shown = l.volume_index(t, base_nt);
            l.t = LayerT::Fixed(wrap(shown, l.vol.nt));
            return;
        }
        if base_nt > 1 {
            self.nav.t = wrap(self.nav.t, base_nt);
        }
    }
}
