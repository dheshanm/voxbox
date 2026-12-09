//! Playing through the volumes of a 4D image (Space): the timer, looping, speed, what stops it, and its buttons.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use voxbox_core::action::Action;
use voxbox_core::app::{App, PLAY_FPS, PLAY_RATES, play_max};
use voxbox_core::render::cmap::ColorMode;
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Volume};

fn phantom(nt: usize) -> Box<Volume> {
    let dir = tempfile::tempdir().unwrap();
    let s = Spec::new([24, 28, 26, nt], DType::I16, synth::diag([24, 28, 26], [-6.0, 7.0, 6.5]));
    let p = synth::write_phantom(&dir.path().join("phantom.nii"), &s).unwrap();
    let mut v = Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap();
    v.path = "data/phantom.nii".into();
    Box::new(v)
}

fn app(nt: usize) -> App {
    let mut a = App::new("phantom.nii".into(), ColorMode::TrueColor, 2.0);
    a.set_volume(phantom(nt));
    a
}

fn key(a: &mut App, code: KeyCode) {
    a.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn space(a: &mut App) {
    key(a, KeyCode::Char(' '));
}

/// Let the timer fire once: tick at the moment the next volume is due.
fn step(a: &mut App) {
    let due = a.playback.run.expect("playing").next;
    a.tick(due);
}

fn frame(a: &App, cols: u16, rows: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap();
    let buf = term.backend().buffer();
    (0..rows)
        .map(|y| (0..cols).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn click(a: &mut App, col: u16, row: u16) {
    let m = |kind| MouseEvent { kind, column: col, row, modifiers: KeyModifiers::NONE };
    a.handle_mouse(m(MouseEventKind::Down(MouseButton::Left)));
    a.handle_mouse(m(MouseEventKind::Up(MouseButton::Left)));
}

#[test]
fn space_plays_a_4d_image_and_pauses_it() {
    let mut a = app(4);
    assert!(a.playback.run.is_none());
    assert!(a.enabled(Action::Play));
    space(&mut a);
    assert!(a.playback.run.is_some());
    assert_eq!(a.checked(Action::Play), Some(true));
    // the volume shown now stays for one interval: no step until then
    a.tick(Instant::now());
    assert_eq!(a.nav.t, 0);
    space(&mut a);
    assert!(a.playback.run.is_none());
    assert_eq!(a.play_wait(Instant::now()), None);
}

#[test]
fn a_3d_image_has_nothing_to_play() {
    let mut a = app(1);
    assert!(!a.enabled(Action::Play));
    space(&mut a);
    assert!(a.playback.run.is_none());
    assert!(!frame(&a, 160, 40).contains("Space play"));
}

#[test]
fn playback_steps_one_volume_per_interval_and_loops() {
    let mut a = app(3);
    space(&mut a);
    let interval = a.play_interval();
    assert_eq!(interval, Duration::from_secs_f64(1.0 / PLAY_FPS));
    assert!(a.play_wait(Instant::now()).unwrap() <= interval);
    let seen: Vec<usize> = (0..5)
        .map(|_| {
            step(&mut a);
            a.nav.t
        })
        .collect();
    assert_eq!(seen, [1, 2, 0, 1, 2], "back to the first volume after the last");
}

#[test]
fn a_late_tick_steps_once_without_catching_up() {
    let mut a = app(8);
    space(&mut a);
    let due = a.playback.run.unwrap().next;
    let late = due + a.play_interval() * 5;
    a.tick(late);
    assert_eq!(a.nav.t, 1);
    // the next step is due no earlier than now
    assert!(a.playback.run.unwrap().next >= late);
}

#[test]
fn manual_volume_moves_pause_playback() {
    for k in [KeyCode::Right, KeyCode::Left, KeyCode::Char(']'), KeyCode::Char('[')] {
        let mut a = app(20);
        a.nav.t = 5;
        space(&mut a);
        key(&mut a, k);
        assert!(a.playback.run.is_none(), "{k:?} pauses");
    }
    // the go-to prompt with a volume
    let mut a = app(4);
    space(&mut a);
    key(&mut a, KeyCode::Char(':'));
    for c in "1 1 1 2".chars() {
        key(&mut a, KeyCode::Char(c));
    }
    key(&mut a, KeyCode::Enter);
    assert_eq!(a.nav.t, 2);
    assert!(a.playback.run.is_none());
}

#[test]
fn a_click_on_the_time_series_plot_pauses_there() {
    let mut a = app(8);
    frame(&a, 140, 40);
    space(&mut a);
    let g = a.pointer.hits.borrow().ts.expect("the plot is drawn").graph;
    click(&mut a, g.x + g.width - 1, g.y + 1);
    assert_eq!(a.nav.t, 7);
    assert!(a.playback.run.is_none());
}

#[test]
fn esc_pauses_without_quitting_or_closing_the_view() {
    let mut a = app(4);
    space(&mut a);
    key(&mut a, KeyCode::Esc);
    assert!(a.playback.run.is_none());
    assert!(!a.req.quit);
    key(&mut a, KeyCode::Char('m'));
    space(&mut a);
    key(&mut a, KeyCode::Esc);
    assert!(a.playback.run.is_none());
    assert!(a.layout.lightbox.is_some(), "the lightbox stays open");
    key(&mut a, KeyCode::Esc);
    assert!(a.layout.lightbox.is_none());
}

#[test]
fn speed_keys_step_through_the_rates_and_stop_at_the_ends() {
    let mut a = app(4);
    space(&mut a);
    key(&mut a, KeyCode::Char('>'));
    assert_eq!(a.playback.fps, 8.0);
    key(&mut a, KeyCode::Char('<'));
    key(&mut a, KeyCode::Char('<'));
    assert_eq!(a.playback.fps, 3.0);
    for _ in 0..40 {
        key(&mut a, KeyCode::Char('<'));
    }
    assert_eq!(a.playback.fps, -play_max(), "the fastest backward");
    assert!(!a.enabled(Action::Backward));
    for _ in 0..40 {
        key(&mut a, KeyCode::Char('>'));
    }
    assert_eq!(a.playback.fps, play_max(), "the fastest forward");
    assert!(!a.enabled(Action::Forward));
    assert!(a.playback.run.is_some(), "changing speed keeps playing");
    // a rate from --fps that isn't one of the steps goes to the next step either way, backward too
    for (from, k, to) in [(4.0, '>', 5.0), (4.0, '<', 3.0), (-4.0, '>', -3.0), (-4.0, '<', -5.0)] {
        a.playback.fps = from;
        key(&mut a, KeyCode::Char(k));
        assert_eq!(a.playback.fps, to, "{k} from {from}");
    }
}

#[test]
fn slowing_down_past_the_slowest_rate_turns_playback_round() {
    let mut a = app(4);
    space(&mut a);
    a.playback.fps = PLAY_RATES[0];
    key(&mut a, KeyCode::Char('<'));
    assert_eq!(a.playback.fps, -PLAY_RATES[0], "the slowest backward: no stop at zero");
    key(&mut a, KeyCode::Char('<'));
    assert_eq!(a.playback.fps, -PLAY_RATES[1], "faster backward");
    key(&mut a, KeyCode::Char('>'));
    key(&mut a, KeyCode::Char('>'));
    assert_eq!(a.playback.fps, PLAY_RATES[0], "forward again");
}

#[test]
fn backward_playback_steps_down_and_loops_from_the_first_to_the_last() {
    let mut a = app(3);
    a.playback.fps = -PLAY_FPS;
    space(&mut a);
    assert_eq!(a.play_interval(), Duration::from_secs_f64(1.0 / PLAY_FPS), "as fast as forward");
    let seen: Vec<usize> = (0..4)
        .map(|_| {
            step(&mut a);
            a.nav.t
        })
        .collect();
    assert_eq!(seen, [2, 1, 0, 2]);
    // turned round as it plays: on from where it is
    for _ in 0..PLAY_RATES.len() * 2 {
        key(&mut a, KeyCode::Char('>'));
    }
    step(&mut a);
    assert_eq!(a.nav.t, 0);
}

#[test]
fn speed_keys_do_nothing_while_paused() {
    let mut a = app(4);
    key(&mut a, KeyCode::Char('<'));
    assert_eq!(a.playback.fps, PLAY_FPS);
    assert!(a.playback.run.is_none());
    assert!(!a.enabled(Action::Forward) && !a.enabled(Action::Backward));
}

#[test]
fn the_direction_shows_in_the_header_and_on_the_plot() {
    let mut a = app(4);
    a.playback.fps = -8.0;
    assert!(frame(&a, 160, 40).contains("Space ◀ play · t hide"), "paused: Space would play backward");
    space(&mut a);
    step(&mut a);
    let f = frame(&a, 160, 40);
    assert!(f.lines().next().unwrap().contains("◀ vol 3 of 0–3 · 8/s"), "{f}");
    assert!(f.contains("Space ‖ ◀ 8/s · t hide"), "{f}");
    assert!(f.lines().last().unwrap().contains("< > speed / reverse"), "{f}");
}

#[test]
fn playback_shows_in_every_view() {
    // panes, zoom view, lightbox: the header says it is playing, at what rate, and the footer how to pause
    for keys in ["", "z", "m"] {
        let mut a = app(4);
        for c in keys.chars() {
            key(&mut a, KeyCode::Char(c));
        }
        space(&mut a);
        step(&mut a);
        assert_eq!(a.nav.t, 1);
        let f = frame(&a, 200, 50);
        assert!(f.lines().next().unwrap().contains("▶ vol 1 of 0–3 · 5/s"), "header, view {keys:?}:\n{f}");
        assert!(f.lines().last().unwrap().contains("Space pause"), "footer, view {keys:?}:\n{f}");
        assert!(f.contains("Space ‖ ▶ 5/s · t hide"), "plot, view {keys:?}:\n{f}");
    }
}

#[test]
fn the_play_button_on_the_plot_toggles_playback() {
    let mut a = app(8);
    let f = frame(&a, 140, 40);
    assert!(f.contains("Space ▶ play · t hide"));
    let ts = a.pointer.hits.borrow().ts.unwrap().panel;
    let row = ts.y + ts.height - 1;
    let space_hit = a
        .pointer
        .hits
        .borrow()
        .keys
        .iter()
        .find(|(r, k)| r.y == row && k.code == KeyCode::Char(' '))
        .map(|(r, _)| *r)
        .expect("a Space button on the plot's border");
    // the words are the button too
    click(&mut a, space_hit.x + space_hit.width - 1, row);
    assert!(a.playback.run.is_some());
    assert_eq!(a.nav.t, 0, "not taken as a pick on the plot");
    frame(&a, 140, 40);
    click(&mut a, space_hit.x, row);
    assert!(a.playback.run.is_none());
}

#[test]
fn the_lightbox_keeps_its_slices_while_playing() {
    let mut a = app(4);
    key(&mut a, KeyCode::Char('m'));
    frame(&a, 160, 40);
    let cached_t = |a: &App| a.layout.lb_extent.borrow().as_ref().map(|c| c.1);
    assert_eq!(cached_t(&a), Some(0));
    space(&mut a);
    step(&mut a);
    step(&mut a);
    frame(&a, 160, 40);
    assert_eq!(a.nav.t, 2);
    assert_eq!(cached_t(&a), Some(0), "the extent from when playback started");
    // paused, the lightbox follows the volume again
    space(&mut a);
    frame(&a, 160, 40);
    assert_eq!(cached_t(&a), Some(2));
}

#[test]
fn playback_stops_when_there_is_nothing_left_to_play() {
    let mut a = app(4);
    space(&mut a);
    a.set_volume(phantom(1));
    a.tick(Instant::now());
    assert!(a.playback.run.is_none());
}
