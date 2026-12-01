//! End-to-end tests of the Jieli classic driver against the simulated T13 ANC.

use qbuds_core::jieli::session::Session;
use qbuds_core::model::T13_ANC;
use qbuds_core::*;

async fn t13() -> (Box<dyn Driver>, sim::SimHandle) {
    let (link, sim) = sim::t13();
    (connect(&T13_ANC, link).await.expect("connect"), sim)
}

fn slot(side: Side, action: TapAction) -> GestureSlot {
    GestureSlot::new(side, action)
}

#[tokio::test(start_paused = true)]
async fn reads_factory_state() {
    let (dev, _sim) = t13().await;
    let s = dev.refresh().await.unwrap();
    assert_eq!(s.name.as_deref(), Some("QCY-T13 ANC"));
    assert_eq!(s.battery.left.map(|l| l.percent), Some(100));
    assert_eq!(s.noise_mode, Some(NoiseMode::Anc));
    assert_eq!(s.game_mode, Some(false));
    assert_eq!(s.sleep, Some(false));
    assert_eq!(s.in_ear_detection, None); // factory 0 = never set
    assert_eq!(s.eq.unwrap().setting, EqSetting::Preset(1));
    assert_eq!(s.eq.unwrap().gains, [-8, -7, -2, 2, -3, 0, 2, 0, 0, 0]);
    assert_eq!(s.gesture(slot(Side::Left, TapAction::Double)), Some(GestureFunction::PlayPause));
    assert_eq!(s.gesture(slot(Side::Right, TapAction::Triple)), Some(GestureFunction::Next));
    assert_eq!(s.gesture(slot(Side::Left, TapAction::Triple)), Some(GestureFunction::VoiceAssistant));
    assert_eq!(s.gesture(slot(Side::Right, TapAction::LongPress)), Some(GestureFunction::NoiseControl));
    assert_eq!(s.gesture(slot(Side::Left, TapAction::Single)), Some(GestureFunction::None));
}

#[tokio::test(start_paused = true)]
async fn switches_noise_modes() {
    let (dev, sim) = t13().await;
    for (mode, wire) in [(NoiseMode::Transparency, 3), (NoiseMode::Off, 2), (NoiseMode::Anc, 1)] {
        dev.set_noise_mode(mode).await.unwrap();
        assert_eq!(sim.state().noise, wire);
        assert_eq!(dev.refresh_live().await.unwrap().noise_mode, Some(mode));
    }
}

#[tokio::test(start_paused = true)]
async fn equalizer_presets_and_custom() {
    let (dev, sim) = t13().await;
    dev.set_eq(EqSetting::Preset(3)).await.unwrap();
    let eq = dev.refresh().await.unwrap().eq.unwrap();
    assert_eq!(eq.setting, EqSetting::Preset(3));
    assert_eq!(eq.gains, [8, 7, 6, 4, 0, 0, 0, 0, 0, 0]);

    let curve = [3, 2, 1, 0, 0, 0, 0, 1, 2, 3];
    dev.set_eq(EqSetting::Custom(curve)).await.unwrap();
    assert_eq!(sim.state().custom_eq, curve);
    assert_eq!(dev.refresh().await.unwrap().eq.unwrap().setting, EqSetting::Custom(curve));

    assert!(matches!(dev.set_eq(EqSetting::Preset(9)).await, Err(Error::InvalidValue(_))));
    assert!(matches!(
        dev.set_eq(EqSetting::Custom([13, 0, 0, 0, 0, 0, 0, 0, 0, 0])).await,
        Err(Error::InvalidValue(_))
    ));
    assert_eq!(sim.state().custom_eq, curve, "rejected values must not reach the device");
}

#[tokio::test(start_paused = true)]
async fn toggles() {
    let (dev, sim) = t13().await;
    dev.set_toggle(Toggle::GameMode, true).await.unwrap();
    assert_eq!(sim.state().work_mode, 2);
    dev.set_toggle(Toggle::Sleep, true).await.unwrap();
    assert_eq!(sim.state().sleep, 1);
    let s = dev.refresh().await.unwrap();
    assert_eq!((s.game_mode, s.sleep), (Some(true), Some(true)));
    dev.set_toggle(Toggle::GameMode, false).await.unwrap();
    assert_eq!(sim.state().work_mode, 1);
    // The T13 has no wear sensor, so in-ear detection is not offered.
    assert!(matches!(dev.set_toggle(Toggle::InEarDetection, true).await, Err(Error::Unsupported(_))));
    assert_eq!(sim.state().in_ear, 0);
}

#[tokio::test(start_paused = true)]
async fn gestures() {
    let (dev, sim) = t13().await;
    let s = slot(Side::Left, TapAction::Single);
    dev.set_gesture(s, GestureFunction::Previous).await.unwrap();
    assert_eq!(dev.refresh().await.unwrap().gesture(s), Some(GestureFunction::Previous));
    dev.set_gesture(s, GestureFunction::None).await.unwrap();
    assert_eq!(dev.refresh().await.unwrap().gesture(s), Some(GestureFunction::None));
    assert!(sim.state().gestures.contains(&[1, 1, 127]));
    // Long press is fixed in the T13 firmware.
    let long = slot(Side::Right, TapAction::LongPress);
    assert!(matches!(dev.set_gesture(long, GestureFunction::Next).await, Err(Error::Unsupported(_))));
    assert!(sim.state().gestures.contains(&[2, 5, 10]));
}

#[tokio::test(start_paused = true)]
async fn lost_write_reply_is_confirmed_by_readback() {
    let (dev, sim) = t13().await;
    sim.drop_next_replies(1);
    dev.set_noise_mode(NoiseMode::Off).await.unwrap();
    assert_eq!(sim.state().noise, 2);
}

#[tokio::test(start_paused = true)]
async fn lost_read_replies_are_retried() {
    let (dev, sim) = t13().await;
    sim.drop_next_replies(2);
    assert_eq!(dev.refresh_live().await.unwrap().noise_mode, Some(NoiseMode::Anc));
}

#[tokio::test(start_paused = true)]
async fn first_reply_lost_on_connect() {
    let (link, sim) = sim::t13();
    sim.drop_next_replies(1);
    let dev = connect(&T13_ANC, link).await.unwrap();
    assert!(dev.refresh().await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn gesture_noise_change_is_seen_by_polling() {
    let (dev, sim) = t13().await;
    sim.press_noise_button();
    assert_eq!(dev.refresh_live().await.unwrap().noise_mode, Some(NoiseMode::Off));
}

#[tokio::test(start_paused = true)]
async fn case_events_are_forwarded() {
    let (dev, sim) = t13().await;
    let mut events = dev.subscribe();
    sim.set_in_case(true, true);
    assert_eq!(events.recv().await.unwrap(), DeviceEvent::Changed);
    // A bud in the case reports 0, which means "no reading".
    assert_eq!(dev.refresh_live().await.unwrap().battery.left, None);
}

#[tokio::test(start_paused = true)]
async fn disconnect_is_reported() {
    let (dev, sim) = t13().await;
    let mut events = dev.subscribe();
    sim.disconnect();
    let got = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv()).await;
    assert_eq!(got.unwrap().unwrap(), DeviceEvent::Disconnected);
}

#[tokio::test(start_paused = true)]
async fn session_refuses_destructive_opcodes() {
    let (link, _sim) = sim::t13();
    let session = Session::start(link);
    for op in [0xC5, 0xE7, 0xD0] {
        assert_eq!(session.request(op, vec![1]).await, Err(Error::Refused(op)));
    }
}

#[test]
fn identifies_models() {
    assert_eq!(identify(sim::VENDOR_ID).model(), Some(&T13_ANC));
}

#[tokio::test(start_paused = true)]
async fn rename() {
    let (dev, sim) = t13().await;
    dev.set_name("  My Buds  ").await.unwrap();
    assert_eq!(sim.state().name, "My Buds");
    assert_eq!(dev.refresh().await.unwrap().name.as_deref(), Some("My Buds"));
    // Empty and over-long names never reach the device.
    assert!(matches!(dev.set_name(" ").await, Err(Error::InvalidValue(_))));
    assert!(matches!(dev.set_name(&"x".repeat(33)).await, Err(Error::InvalidValue(_))));
    assert_eq!(sim.state().name, "My Buds");
}

#[tokio::test(start_paused = true)]
async fn volume_balance() {
    let (dev, sim) = t13().await;
    dev.set_volume_balance(30).await.unwrap();
    assert_eq!(sim.state().volume_balance, 30);
    assert_eq!(dev.refresh().await.unwrap().volume_balance, Some(30));
    assert!(matches!(dev.set_volume_balance(101).await, Err(Error::InvalidValue(_))));
    assert_eq!(sim.state().volume_balance, 30);
}
