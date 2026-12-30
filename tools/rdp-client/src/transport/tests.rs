use super::*;
use ironrdp_pdu::input::{
    fast_path::{FastPathInputEvent as Event, KeyboardFlags},
    mouse::PointerFlags,
};

fn key(k: &mut input::Keyboard, code: u32, pressed: bool) -> Vec<Event> {
    match k.map(Request::Key { code, pressed }).unwrap() {
        RdpInputEvent::FastPath(events) => events.into_vec(),
        _ => panic!("expected keyboard events"),
    }
}

#[test]
fn desktop_request_builds_a_real_strict_nla_config() {
    use ironrdp_pdu::rdp::capability_sets::MajorPlatformType;
    for (host, username, domain) in [
        ("127.0.0.1", "test-user", None),
        ("::1", "LAB\\test-user", Some("LAB")),
    ] {
        let mut start = wire::Start {
            host: host.into(),
            port: 3390,
            user: username.into(),
            password: "fixture-only".into(),
            width: 960,
            height: 600,
            scale: 125,
            read_only: false,
        };
        let cfg = session_config(&mut start).expect("all required client fields must be provided");
        assert_eq!(cfg.destination().name(), host);
        assert_eq!(cfg.destination().port(), 3390);
        assert!(start.password.is_empty());
        assert!(cfg.connector().enable_credssp);
        assert!(!cfg.connector().enable_tls);
        assert_eq!(cfg.connector().domain.as_deref(), domain);
        assert_ne!(cfg.connector().platform, MajorPlatformType::UNSPECIFIED);
        assert!(matches!(
            cfg.certificate_validation(),
            CertificateValidation::Strict
        ));
        assert!(cfg.certificate_validation_callback().is_none());
    }
}

#[test]
fn shortcuts_release_modifiers_and_plain_text_remains_unicode() {
    let mut k = input::Keyboard::default();
    assert!(matches!(&key(&mut k, 0xffe3, true)[..],
        [Event::KeyboardEvent(flags, 0x1d)] if flags.is_empty()));
    assert!(matches!(&key(&mut k, u32::from('C'), true)[..],
        [Event::KeyboardEvent(flags, 0x2e)] if flags.is_empty()));
    assert!(matches!(&key(&mut k, 0xffe3, false)[..],
        [Event::KeyboardEvent(flags, 0x1d)] if flags.contains(KeyboardFlags::RELEASE)));
    assert!(matches!(
        &key(&mut k, u32::from('c'), true)[..],
        [Event::UnicodeKeyboardEvent(_, 99)]
    ));
    assert!(matches!(
        &key(&mut k, 0x01004e2d, true)[..],
        [Event::UnicodeKeyboardEvent(_, 0x4e2d)]
    ));
    assert!(matches!(
        &key(&mut k, 0x0101f600, true)[..],
        [
            Event::UnicodeKeyboardEvent(_, 0xd83d),
            Event::UnicodeKeyboardEvent(_, 0xde00)
        ]
    ));
    assert!(matches!(&key(&mut k, 0xff51, false)[..],
        [Event::KeyboardEvent(flags, 0x4b)] if flags.contains(KeyboardFlags::EXTENDED | KeyboardFlags::RELEASE)));
}

#[test]
fn drag_moves_and_release_are_distinct_from_wheel_events() {
    let mut k = input::Keyboard::default();
    for (pressed, wheel, expected) in [
        (true, 0, PointerFlags::LEFT_BUTTON | PointerFlags::DOWN),
        (true, 0, PointerFlags::MOVE),
        (false, 0, PointerFlags::LEFT_BUTTON),
        (false, -120, PointerFlags::VERTICAL_WHEEL),
    ] {
        let input = Request::Mouse {
            x: 319,
            y: 127,
            button: 1,
            pressed,
            wheel,
        };
        let Some(RdpInputEvent::FastPath(events)) = k.map(input) else {
            panic!("missing event")
        };
        let [Event::MouseEvent(mouse)] = &events[..] else {
            panic!("expected one mouse event")
        };
        assert_eq!(mouse.flags, expected);
        assert_eq!((mouse.x_position, mouse.y_position), (319, 127));
        assert_eq!(mouse.number_of_wheel_rotation_units, wheel);
    }
}

#[tokio::test]
async fn pixel_patch_has_the_expected_coordinates_and_rgba_bytes() {
    let mut pipe = Vec::new();
    frame(&mut pipe, [4, 2, 1, 1, 2, 1], vec![0x00112233, 0x00ff8000])
        .await
        .unwrap();
    assert_eq!(
        pipe,
        [
            wire::PATCH,
            4,
            0,
            2,
            0,
            1,
            0,
            1,
            0,
            2,
            0,
            1,
            0,
            17,
            34,
            51,
            255,
            255,
            128,
            0,
            255
        ]
    );
    pipe.clear();
    assert!(
        frame(&mut pipe, [4, 2, 3, 1, 2, 1], vec![1, 2])
            .await
            .is_err()
    );
    assert!(pipe.is_empty());
}
