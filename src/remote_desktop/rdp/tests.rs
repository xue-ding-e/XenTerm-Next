use super::*;

#[tokio::test]
async fn helper_patches_compose_and_resize_clears_old_pixels() {
    let (events, mut updates) = unbounded_channel();
    let data = [
        wire::EXTENT,
        2,
        0,
        1,
        0,
        wire::READY,
        wire::PATCH,
        2,
        0,
        1,
        0,
        1,
        0,
        0,
        0,
        1,
        0,
        1,
        0,
        17,
        34,
        51,
        255,
        wire::PATCH,
        2,
        0,
        1,
        0,
        0,
        0,
        0,
        0,
        1,
        0,
        1,
        0,
        1,
        2,
        3,
        255,
        wire::EXTENT,
        1,
        0,
        2,
        0,
        wire::PATCH,
        1,
        0,
        2,
        0,
        0,
        0,
        1,
        0,
        1,
        0,
        1,
        0,
        255,
        128,
        0,
        255,
        wire::CLOSED,
    ];
    read_frames("preview".into(), &data[..], &events)
        .await
        .unwrap();
    assert!(matches!(
        updates.try_recv(),
        Ok(Output::Resized(DesktopSize {
            width: 2,
            height: 1
        }))
    ));
    assert!(
        matches!(updates.try_recv(), Ok(Output::Connected(info)) if info.session_id.as_str()=="preview")
    );
    for expected in [
        [0, 0, 0, 0, 17, 34, 51, 255],
        [1, 2, 3, 255, 17, 34, 51, 255],
        [0, 0, 0, 0, 255, 128, 0, 255],
    ] {
        let mut event = updates.try_recv().unwrap();
        if let Output::Resized(size) = event {
            assert_eq!(size, DesktopSize::new(1, 2));
            event = updates.try_recv().unwrap();
        }
        let Output::Frame(frame) = event else {
            panic!("missing frame")
        };
        assert_eq!(frame.format, PixelFormat::Rgba8);
        assert_eq!(frame.pixels, expected);
    }
    assert!(updates.try_recv().is_err());
}

#[tokio::test]
async fn helper_exit_before_activation_does_not_mark_the_tab_connected() {
    let (events, mut updates) = unbounded_channel();
    for message in [wire::CLOSED, wire::ERROR] {
        let result = read_frames("preview".into(), &[message][..], &events).await;
        assert!(matches!(result, Err(Error::Transport(_))));
        assert!(updates.try_recv().is_err());
    }
}
