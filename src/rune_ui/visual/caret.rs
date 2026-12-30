//! Pixel-level checks. Compare the final glyph of the same shape when it
//! appears near the left edge and hundreds of cells further to the right.
use super::*;
use rune::render::{Gpu, Offscreen, Renderer, OFFSCREEN_FORMAT};

fn probe(screen: &BuiltScreen, cx: &mut Cx<BuiltScreen>) -> El {
    let mut cache = terminal_grid::GridCache::default();
    terminal_grid::terminal_grid(
        screen,
        &workbench_kit(),
        &[],
        terminal_grid::Viewport {
            metrics: TerminalMetrics::new(cx.env().scale, 12., 1., terminal_grid::family("")),
            size: (256, 9),
            focused: true,
            preedit: "",
            cache: &mut cache,
        },
    )
}

fn extent(
    rgba: &[u8],
    w: u32,
    top: u32,
    bottom: u32,
    is_ink: impl Fn(&[u8]) -> bool,
) -> Option<(u32, u32)> {
    let mut first = w;
    let mut end = 0;
    for y in top..bottom {
        for x in 0..w {
            let pos = ((y * w + x) * 4) as usize;
            if is_ink(&rgba[pos..pos + 4]) {
                first = first.min(x);
                end = end.max(x + 1);
            }
        }
    }
    (first < end).then_some((first, end))
}

#[test]
fn mouse_pty_and_cell_coordinates_round_trip_at_each_scale() {
    for scale in [1., 1.25, 1.3333334, 1.5, 1.75, 2.] {
        for font in [8., 12., 13., 17., 22., 32.] {
            let pitch = TerminalMetrics::new(scale, font, 1., terminal_grid::family(""));
            let size = (402, 175);
            for step in [pitch.width, pitch.height] {
                assert!((step * scale - (step * scale).round()).abs() < 0.001);
            }
            assert_eq!(
                pitch.viewport(pitch.width * 402., pitch.height * 175.),
                size
            );
            for row in [0, 1, 10, 62, 174] {
                for col in [0, 1, 3, 37, 81, 157, 302, 401] {
                    assert_eq!(
                        pitch.point(
                            (col as f32 + 0.5) * pitch.width,
                            (row as f32 + 0.5) * pitch.height,
                            size
                        ),
                        (col, row)
                    );
                }
            }
            assert_eq!(pitch.point(-1., -1., size), (0, 0));
            assert_eq!(pitch.point(1e5, 1e5, size), (401, 174));
        }
    }
}

#[test]
fn long_unicode_output_keeps_a_valid_final_prompt() {
    let mut state = fixture();
    let id = "demo-0";
    let generation = state.session_aux[id].generation;
    let buffer = terminal_grid::new_buffer(&state.store.borrow(), 24, 80);
    state
        .term_buffers
        .insert(id.into(), Arc::new(Mutex::new(buffer)));
    // A 256 KiB window starts in the middle of a three-byte character.
    for _ in 0..17 {
        state.apply_session_event(id, generation, SessionEvent::Output("文".repeat(5500)));
    }
    state.apply_session_event(id, generation, SessionEvent::Output("\r\n终端$ pwd".into()));
    let rendered = &state.terminal_screens[id];
    assert_eq!(rendered.cursor_col, 9);
    assert_eq!(
        state.term_buffers[id].lock().unwrap().displayed_text[rendered.cursor_row as usize],
        "终端$ pwd"
    );
}

#[test]
fn hidden_cursor_and_blank_rows_obey_vt_position() {
    let state = fixture();
    let mut b = terminal_grid::new_buffer(&state.store.borrow(), 20, 100);
    b.ingest(b"first\r\n\r\n\r\n\x1b[?25l");
    assert_eq!(b.render().cursor_row, -1);
    b.ingest("\x1b[?25h\x1b[13;14H中a\u{301}".as_bytes());
    let screen = b.render();
    assert_eq!((screen.cursor_row, screen.cursor_col), (12, 16));
    b.ingest(b"\x1b[?1049h\x1b[?25l\x1b[12;72H");
    assert_eq!(b.render().cursor_row, -1);
    b.ingest(b"\x1b[?25h");
    let screen = b.render();
    assert_eq!((screen.cursor_row, screen.cursor_col), (11, 71));
}

#[test]
#[ignore = "requires a headless GPU"]
fn long_utf8_and_ansi_rows_keep_the_same_pitch_as_the_ssh_caret() {
    let state = fixture();
    let store = state.store.borrow();
    let gpu = Gpu::test_headless().expect("headless GPU");
    let out = std::path::PathBuf::from(
        std::env::var_os("XT_VISUAL_DIR").unwrap_or_else(|| "target/visual".into()),
    );
    std::fs::create_dir_all(&out).unwrap();
    let mut problems = Vec::new();
    let mut report =
        String::from("scale,row,vt_col,nominal_left,cyan_glyph_left,cyan_glyph_end,centre_delta\n");
    for scale in [1_f32, 1.25, 1.5, 1.75, 2., 1.3333334] {
        let cols = [1, 8, 31, 67, 112, 149, 197, 223, 247];
        let mut b = terminal_grid::new_buffer(&store, 9, 256);
        for (r, c) in cols.iter().copied().enumerate() {
            // Use cursor addressing to place the start of the mixed-width run.
            let s = if c < 10 {
                "i".repeat(c)
            } else if r % 3 == 0 {
                format!(
                    "\x1b[1m{}Δ\x1b[0m{}",
                    "W".repeat(c / 2),
                    "i".repeat(c - c / 2 - 1)
                )
            } else if r % 3 == 1 {
                format!("{}文件e\u{301}\x1b[1;33m中文\x1b[0m", "X".repeat(c - 9))
            } else {
                format!("{}\x1b[33m   \x1b[0m", "m".repeat(c - 3))
            };
            b.ingest(format!("\x1b[{};1H{s}\x1b[38;2;0;255;255mH\x1b[0m", r + 1).as_bytes());
        }
        let screen = b.render();
        assert_eq!((screen.cursor_col, screen.cursor_row), (248, 8));
        // Physical pitch is part of the fixture, independent of the rendering helper.
        let cell_width = (7.2 * scale).round() / scale;
        let cell_height = (14. * scale).round() / scale;
        let width = 256. * cell_width;
        let height = 9. * cell_height;
        let w = (width * scale).ceil() as u32;
        let h = (height * scale).ceil() as u32;
        let mut rt = Runtime::new(screen, probe, (width, height), Env::new(true, scale));
        for _ in 0..3 {
            rt.frame(1. / 60.);
            rt.settle_all();
        }
        let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
        let target = Offscreen::new(&gpu.device, w, h);
        renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
        let rgba = target.read(&gpu.device);
        let file = out.join(format!("caret-{}.png", (scale * 100.).round() as i32));
        image::save_buffer(file, &rgba, w, h, image::ColorType::Rgba8).unwrap();
        for (r, c) in cols.iter().copied().enumerate() {
            let left = c as f32 * cell_width * scale;
            let top = (r as f32 * cell_height * scale).round() as u32;
            let bottom = ((r + 1) as f32 * cell_height * scale).round() as u32;
            let bounds = extent(&rgba, w, top, bottom, |p| {
                p[1] > 120 && p[2] > 120 && p[0] < 60
            });
            let Some((a, z)) = bounds else {
                problems.push(format!("scale {scale}, missing marker on row {r}"));
                continue;
            };
            let delta = (a + z) as f32 * 0.5 - left - 0.5 * cell_width * scale;
            report.push_str(&format!("{scale},{r},{c},{left:.2},{a},{z},{delta:.2}\n"));
            if delta.abs() > 1.51 {
                problems.push(format!("scale {scale} col {c}: {delta:.1}px"));
            }
            if r == 8 {
                let red = extent(&rgba, w, top, bottom, |p| {
                    p[0] > 150 && p[1] < 110 && p[2] < 110
                });
                let expected = ((c + 1) as f32 * cell_width * scale).round() as u32;
                if !red.is_some_and(|(x, _)| x.abs_diff(expected) <= 1 && z <= x + 1) {
                    problems.push(format!(
                        "scale {scale} caret {red:?} expected {expected}, glyph ends {z}"
                    ));
                }
            }
        }
    }
    std::fs::write(out.join("caret-metrics.csv"), report).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
}
