//! Sheets and pushed pages over a tab, and the order back takes them in.
use seasoncat_ui::*;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, PointerEventButton, WindowAdapter, WindowEvent};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The test's own clock, so a sheet's leaving spring runs out without waiting on it.
static CLOCK_MS: AtomicU64 = AtomicU64::new(0);

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }

    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(CLOCK_MS.load(Ordering::SeqCst))
    }
}

/// Draws and moves the clock past a sheet's rise and its leaving spring (`SnapSheet`'s
/// 520 ms), as FlClash's route pop plays its exit before the sheet's state goes.
fn settle(window: &MinimalSoftwareWindow) {
    let size = window.size();
    let mut buf = vec![slint::Rgb8Pixel::default(); (size.width * size.height) as usize];
    for _ in 0..12 {
        window.request_redraw();
        window.draw_if_needed(|r| {
            r.render(&mut buf, size.width as usize);
        });
        CLOCK_MS.fetch_add(100, Ordering::SeqCst);
        slint::platform::update_timers_and_animations();
    }
}

fn frame(window: &MinimalSoftwareWindow, ms: u64) {
    CLOCK_MS.fetch_add(ms, Ordering::SeqCst);
    slint::platform::update_timers_and_animations();
    let size = window.size();
    let mut buf = vec![slint::Rgb8Pixel::default(); (size.width * size.height) as usize];
    window.request_redraw();
    window.draw_if_needed(|r| {
        r.render(&mut buf, size.width as usize);
    });
}

fn touch(ui: &AppWindow, x: f32, y: f32, phase: u8) {
    let position = slint::LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    ui.window().dispatch_event(match phase {
        0 => WindowEvent::PointerPressed { position, button },
        1 => WindowEvent::PointerMoved { position },
        _ => WindowEvent::PointerReleased { position, button },
    });
}

fn back(ui: &AppWindow) {
    let text: slint::SharedString = Key::Back.into();
    let w = ui.window();
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
}

#[test]
fn navigation() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    window.set_size(slint::PhysicalSize::new(412, 892));
    let ui = AppWindow::new().unwrap();
    ui.on_page_meta(|page, _| PageMeta {
        known: page == "scripts" || page == "advanced",
        title: page.clone(),
        parent: if page == "scripts" { "advanced" } else { "" }.into(),
        ..Default::default()
    });
    let feeds = Rc::new(std::cell::RefCell::new(Vec::new()));
    let f = feeds.clone();
    ui.on_req_feed(move |open, segment| f.borrow_mut().push((open, segment)));
    ui.show().unwrap();

    // 前往配置脚本 pushes 脚本 over the extend page; back returns to it, not to 进阶配置.
    ui.set_tab(2);
    ui.set_profiles_page("extend".into());
    ui.invoke_open_tools("scripts".into());
    assert_eq!(ui.get_tab(), 2);
    assert!(ui.get_tools_over());
    assert_eq!(ui.get_tools_page(), "scripts");
    back(&ui);
    assert_eq!(ui.get_tools_page(), "");
    assert!(!ui.get_tools_over());
    assert_eq!(ui.get_tab(), 2);
    assert_eq!(ui.get_profiles_page(), "extend");

    ui.set_tab(3);
    ui.set_profiles_page("".into());
    ui.invoke_open_tools("scripts".into());
    assert!(!ui.get_tools_over());
    back(&ui);
    assert_eq!(ui.get_tools_page(), "advanced");

    // The stats card's sheet keeps polling and closes before the dashboard is left.
    ui.set_tools_page("".into());
    ui.set_tab(0);
    ui.invoke_open_feed(2);
    assert!(ui.get_feed_open());
    assert!(ui.get_req_visible());
    settle(&window);
    ui.set_feed_searching(true);
    back(&ui);
    assert!(ui.get_feed_open());
    assert!(!ui.get_feed_searching());
    // Back drops the sheet on its spring; it closes, and its feed stops, once that has run.
    back(&ui);
    assert!(ui.get_feed_open());
    settle(&window);
    assert!(!ui.get_feed_open());
    assert!(!ui.get_req_visible());
    assert_eq!(ui.get_tab(), 0);
    assert_eq!(*feeds.borrow(), vec![(true, 2), (false, 0)]);

    ui.invoke_open_group_sheet();
    assert!(ui.get_group_sheet_open());
    settle(&window);
    back(&ui);
    settle(&window);
    assert!(!ui.get_group_sheet_open());
    assert_eq!(ui.get_tab(), 0);

    ui.set_profile_sheet_open(true);
    settle(&window);
    ui.set_ctx_kind("provider".into());
    back(&ui);
    assert_eq!(ui.get_ctx_kind(), "");
    assert!(ui.get_profile_sheet_open());
    back(&ui);
    settle(&window);
    assert!(!ui.get_profile_sheet_open());

    // A press that catches a settle and never drags lets it reach its own detent (`_dragEnd`).
    ui.invoke_open_feed(2);
    settle(&window);
    assert!(!ui.get_feed_tall());
    touch(&ui, 206.0, 600.0, 0);
    for i in 1..=6 {
        frame(&window, 16);
        touch(&ui, 206.0, 600.0 - 18.0 * i as f32, 1);
    }
    touch(&ui, 206.0, 492.0, 2);
    assert!(ui.get_feed_tall());
    touch(&ui, 206.0, 700.0, 0);
    slint::platform::update_timers_and_animations();
    touch(&ui, 206.0, 700.0, 2);
    settle(&window);
    assert!(ui.get_feed_tall());
    back(&ui);
    settle(&window);
    assert!(!ui.get_feed_open());
    let spring = ui.global::<SheetMotion>();
    assert!(!spring.invoke_settled(-200.0, 0.0, 1.0, 0.2));
    assert!(spring.invoke_settled(-300.0, 0.0, 1.0, 0.5));
    assert!(spring.invoke_velocity(-300.0, 0.0, 1.0, 0.05) > 0.0);
    assert!((spring.invoke_velocity(-300.0, 1000.0, 0.8, 0.0) - 1000.0).abs() < 0.1);

    // A sheet's grabber or title bar let go: past half its height, or flung down at the
    // release, it closes; flung back up it stays.
    let drag = ui.global::<SheetDrag>();
    assert!(drag.invoke_closes(260.0, 500.0, 0.0));
    assert!(!drag.invoke_closes(200.0, 500.0, 0.0));
    assert!(drag.invoke_closes(120.0, 500.0, 900.0));
    assert!(!drag.invoke_closes(120.0, 500.0, 600.0));
    assert!(!drag.invoke_closes(300.0, 500.0, -900.0));
    assert_eq!(drag.invoke_speed(110.0, 1050, 100.0, 1040, 0.0), 500.0);
    assert_eq!(drag.invoke_speed(110.0, 1060, 100.0, 1050, 500.0), 750.0);
    assert_eq!(drag.invoke_speed(110.0, 1050, 110.0, 1050, 300.0), 300.0);

    // A group's rows unfold on UIKit's outline spring: still at the touch, within a thousandth
    // after 0.367 s, and a turn mid-motion starts from where the block stands at its speed.
    let unfold = ui.global::<UnfoldMotion>();
    assert_eq!(unfold.invoke_at(0.0, 1.0, 0.0, 0.0), 0.0);
    assert_eq!(unfold.invoke_velocity(0.0, 1.0, 0.0, 0.0), 0.0);
    assert!(unfold.invoke_at(0.0, 1.0, 0.0, 0.1) > 0.5);
    assert!(!unfold.invoke_settled(0.0, 1.0, 0.0, 0.3));
    assert!(unfold.invoke_settled(0.0, 1.0, 0.0, 0.37));
    assert!(unfold.invoke_settled(1.0, 0.0, 0.0, 0.37));
    let (x, v) = (
        unfold.invoke_at(0.0, 1.0, 0.0, 0.08),
        unfold.invoke_velocity(0.0, 1.0, 0.0, 0.08),
    );
    assert!(v > 0.0);
    assert!((unfold.invoke_at(x, 0.0, v, 0.0) - x).abs() < 1e-6);
    assert!(unfold.invoke_at(x, 0.0, v, 0.02) > x);
    assert!(unfold.invoke_at(x, 0.0, v, 0.5) < 0.001);

    // A tab tap mid-switch: every page in view keeps its place and the new tab ends centred.
    let tabs = ui.global::<TabMotion>();
    type View = (i32, i32, f32, f32);
    let at = |t: i32, tab: i32, s: View| tabs.invoke_u(t, tab, s.0, s.1, s.2, s.3);
    let shown = |u: f32| u.abs() < 0.999;
    let mut cases = Vec::new();
    for pos in [0.0f32, 0.3, 0.5, 0.7, 1.0] {
        for n in [0, 1, 3] {
            cases.push((2, (0, -1, 1.0f32, pos), n));
        }
    }
    let mid = tabs.invoke_turn(3, 2, 0, -1, 1.0, 0.8);
    assert_eq!((mid.prev, mid.trail), (2, 0));
    let mid = (
        mid.prev,
        mid.trail,
        mid.side,
        mid.start + (1.0 - mid.start) * 0.1,
    );
    for n in [0, 1, 2] {
        cases.push((3, mid, n));
    }
    for (tab, before, n) in cases {
        let trail = if shown(at(before.1, tab, before)) {
            before.1
        } else {
            -1
        };
        let turn = tabs.invoke_turn(n, tab, before.0, trail, before.2, before.3);
        let after = (turn.prev, turn.trail, turn.side, turn.start);
        for page in [turn.prev, turn.trail, n] {
            let u = at(page, n, after);
            let was = [tab, before.0, trail].contains(&page) && shown(at(page, tab, before));
            if page >= 0 && shown(u) && was {
                assert!(
                    (u - at(page, tab, before)).abs() < 1e-4,
                    "{tab}->{n} {before:?}: {page}"
                );
            }
        }
        assert!(at(n, n, (turn.prev, turn.trail, turn.side, 1.0)).abs() < 1e-4);
    }

    let reveal = ui.global::<Reveal>();
    assert_eq!(reveal.invoke_offset(100.0, 50.0, 0.0, 400.0, 1000.0), 0.0);
    assert_eq!(
        reveal.invoke_offset(500.0, 50.0, 0.0, 400.0, 1000.0),
        -325.0
    );
    assert_eq!(
        reveal.invoke_offset(950.0, 50.0, 0.0, 400.0, 1000.0),
        -600.0
    );
    assert_eq!(
        reveal.invoke_offset(450.0, 50.0, 300.0, 400.0, 1000.0),
        -300.0
    );

    // `RecordLabelLine` laid out from given widths, so no font is measured.
    let line = ui.global::<RecordLine>();
    let widths = |w: &[f32]| slint::ModelRc::new(slint::VecModel::from(w.to_vec()));
    assert_eq!(line.invoke_before(widths(&[40.0, 30.0]), 2), 78.0);
    let l = line.invoke_layout(200.0, 100.0, 16.0, 20.0, widths(&[40.0, 30.0]), 2);
    assert!(l.text_shown && l.last_shown);
    assert_eq!((l.text_w, l.last_w, l.before_last), (100.0, 30.0, 44.0));
    let l = line.invoke_layout(150.0, 100.0, 16.0, 20.0, widths(&[40.0, 30.0]), 2);
    assert_eq!(l.text_w, 72.0);
    let l = line.invoke_layout(90.0, 100.0, 16.0, 20.0, widths(&[40.0, 30.0]), 2);
    assert!(!l.text_shown && l.last_shown);
    assert_eq!(l.text_w, 0.0);
    let l = line.invoke_layout(100.0, 0.0, 16.0, 20.0, widths(&[40.0, 80.0]), 2);
    assert!(!l.text_shown && l.last_shown);
    assert_eq!(l.last_w, 56.0);
    let l = line.invoke_layout(60.0, 0.0, 16.0, 20.0, widths(&[40.0, 30.0]), 2);
    assert!(!l.last_shown);
    let l = line.invoke_layout(30.0, 20.0, 16.0, 20.0, widths(&[]), 0);
    assert!(l.text_shown && !l.last_shown);
    assert_eq!(l.text_w, 20.0);

    let card = ui.global::<ProxyCardMetrics>();
    for scale in [1.0f32, 1.3] {
        ui.global::<Type>().set_scale(scale);
        let need = 16.0 + 2.0 * card.get_name_line() + 4.0 + card.get_foot_line();
        assert!(card.invoke_height(1) >= need);
        assert!(card.invoke_height(0) >= need - card.get_name_line());
        assert!(card.invoke_height(2) >= need + card.get_caption_line() + 6.0);
    }
    assert_eq!(card.invoke_sticky(40.0, 300.0), 0.0);
    assert_eq!(card.invoke_sticky(-120.0, 300.0), 120.0);
    assert_eq!(card.invoke_sticky(-500.0, 300.0), 300.0);
    assert_eq!(card.invoke_sticky(-10.0, -8.0), 0.0);

    // Cancel shrinks the search field and its cancel button on one spring, down to nothing
    // before the bar comes back at 0.33 s and with no step on the way.
    let search = ui.global::<SearchMotion>();
    assert_eq!(search.invoke_growth(true, 1.0, 0.0), 1.0);
    let mut last = 1.0f32;
    for i in 1..=33 {
        let g = search.invoke_growth(true, 1.0, i as f32 / 100.0).max(0.0);
        assert!(g <= last + 1e-4 && last - g < 0.25, "{i}: {last} -> {g}");
        last = g;
    }
    assert!(last < 0.01);
    // The bar fades back in under the closing field, as FlClash's returning frame: the title
    // over 0.08 to 0.19 s, the back button over 0.16 to 0.19 s, the actions over 0.18 to 0.26 s.
    assert!(search.invoke_title(0.08) < 0.001);
    assert!((search.invoke_title(0.135) - 0.5).abs() < 1e-4);
    assert!(search.invoke_title(0.19) > 0.999);
    assert!(search.invoke_leading(0.16) < 0.001);
    assert!(search.invoke_leading(0.19) > 0.999);
    assert!(search.invoke_actions(0.18) < 0.001);
    assert!(search.invoke_actions(0.26) > 0.999);
    assert!(search.invoke_actions(0.2) < search.invoke_title(0.2));
}
