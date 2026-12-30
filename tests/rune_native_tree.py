"""Check rendered selection and fold behaviour on the test's own Xvfb."""
import io
import subprocess
import time

from PIL import Image, ImageChops


def exercise(env, win, scale, target, trace, stable, processes, poll):
    # Xvfb -displayfd; never inherit DISPLAY or credentials from the caller.
    server, _, app = processes
    if (server.args[0] != "Xvfb" or "-displayfd" not in server.args
            or env["XAUTHORITY"] != server.args[server.args.index("-auth") + 1]
            or not env["DISPLAY"].startswith(":") or not env["DISPLAY"][1:].isdigit()):
        raise RuntimeError("Expected a fresh, private display")
    images = []

    def px(n):
        return round(n * scale)

    def box(*bounds):
        return tuple(map(px, bounds))

    def run(*args):
        if any(proc.poll() is not None for proc in processes):
            raise RuntimeError("An isolated X11 process unexpectedly exited")
        return subprocess.check_output(args, env=env, stderr=trace, timeout=8)

    def pointer(*args):
        run("xdotool", *map(str, args))

    def point(x, y):
        return ["mousemove", "--window", win, px(x), px(y)]

    def click(x, y):
        pointer(*point(x, y), "click", 1, *point(690, 485))

    # Inspect the middle of each 28 pt row. Ignore the green toolbar
    # controls, labels and icons. Never rely on internal widget state.
    def markers(image):
        result = []
        for i in range(10):
            mid = 192 + 28 * i
            region = image.crop(box(30, mid - 7, 130, mid + 7))
            green = sum(abs(r - 32) <= 1 and abs(g - 71) <= 1 and abs(b - 48) <= 1
                        for r, g, b in region.getdata())
            if green > 350 * scale * scale:
                result.append(i)
        return result

    def rows(image):
        # "Connect" stays pinned to the right, even on a narrow screen.
        return sum(
            sum(g > 120 and g > 1.5 * r and g > 1.22 * b
                for r, g, b in image.crop(box(517, y - 13, 572, y + 13)).getdata())
            > 450 * scale * scale for y in (210, 262)
        )

    def expect(label, marker, count=1, *, check=None):
        screen = target / f"tree-{px(100)}-{label}.png"
        last = {}

        def capture():
            data = run("import", "-window", win, "png:-")
            with Image.open(io.BytesIO(data)) as picture:
                image = picture.convert("RGB")
            if image.size != stable.size:
                raise RuntimeError(f"{label}: unexpected client size {image.size}")
            last.update(image=image, band=markers(image), count=rows(image))
            wanted = [] if marker is None else [marker]
            if last["band"] != wanted or last["count"] != count:
                return None
            if check is not None and not check(image):
                return None
            return image
        try:
            image = poll(capture, f"tree {label}, expected marker {marker}, rows {count}",
                         processes, timeout=7)
        except RuntimeError as error:
            if "image" in last:
                last.pop("image").save(screen)
            raise RuntimeError(f"{error}, observed {last}") from error
        image.save(screen)
        images.append(dict(action=label, markers=last["band"], rows=last["count"],
                           screen=screen.name))
        return image

    # Confirm the displayed window is the one launched on this private server.
    if int(run("xdotool", "getwindowpid", win)) != app.pid:
        raise RuntimeError("Test window PID mismatch")
    if markers(stable) != [2]:
        raise RuntimeError(f"Unexpected initial tree markers {markers(stable)}")
    saved_row = 192 + 28 * 6
    click(82, saved_row)
    expanded = expect("group", 6)
    for branch, index in (("saved", 7), ("recent", 3), ("favorite", 1), ("frequent", 5)):
        click(90, 192 + 28 * index)
        expect(branch, index)
    click(82, saved_row)
    expect("back", 6)
    subtree = box(10, 377, 130, 470)
    table = box(144, 184, 689, 291)

    def same(image, region):
        return not ImageChops.difference(image.crop(region), expanded.crop(region)).getbbox()

    click(82, saved_row)
    expect("collapsed", 6, check=lambda i: not same(i, subtree) and same(i, table))
    click(82, saved_row)
    expect("expanded", 6, check=lambda i: same(i, subtree) and same(i, table))

    # Select all, then move Beta from Ops into the *already current* group.
    # Both rows should be present with just Beta active and no batch bar.
    click(165, 161)
    toolbar = box(145, 94, 403, 134)
    expect("checked", 6, check=lambda i: not same(i, toolbar))
    pointer(*point(90, 444), "mousedown", 1)
    try:
        time.sleep(.52)
        pointer(*point(103, 444), "sleep", .1, *point(82, saved_row), "sleep", .18)
    finally:
        pointer("mouseup", 1, *point(690, 485))
    expect("dropped", 8, 2, check=lambda i: same(i, toolbar))
    click(82, saved_row)
    expect("refolded", 6, 2)
    click(82, saved_row)
    expect("restored", 8, 2)

    # A range and its checkboxes should expire together on protocol change.
    click(428, 210)
    expect("first", 7, 2)
    pointer("keydown", "Shift_L")
    try:
        click(428, 262)
    finally:
        pointer("keyup", "Shift_L")
    expect("range", 6, 2, check=lambda i: not same(i, toolbar))
    click(262, 70)
    expect("vnc", None, 0)
    click(25, 70)
    expect("returned", 6, 2, check=lambda i: same(i, toolbar) and
           all(max(i.getpixel((px(344), px(y)))) < 15 for y in (210, 262)))

    # Unstar the only favorite. No stale row should be restored on Enter.
    click(82, 192)
    expect("favorites", 0)
    click(90, 220)
    expect("last-favorite", 1)
    click(208, 210)
    expect("unstarred", 0, 0)
    pointer("key", "Return")
    expect("after-enter", 0, 0)
    return images
