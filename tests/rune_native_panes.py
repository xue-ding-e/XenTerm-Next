"""Run a minimum-size SSH split session on the test's private Xvfb."""
from rune_native_ssh import caret, prompt_visible


def exercise(client, target):
    frames = []
    px = client.px
    cell = px(12 * .6)

    def keys(*names):
        client.input("key", "--delay", 36, *names)

    def wait(name, predicate):
        last = {}
        path = target / f"split-{px(100)}-{name}.png"

        def ready():
            image = client.capture()
            box = caret(image, client.scale, cell, panes=True)
            last.update(image=image, box=box)
            if box and predicate(image, box):
                return box

        try:
            box = client.wait(ready, f"split {name}", timeout=16)
        except RuntimeError as err:
            if "image" in last:
                last.pop("image").save(path)
            raise RuntimeError(f"{err}, observed {last}") from err
        last["image"].save(path)
        frames.append(dict(step=name, caret=box, screen=path.name))
        return box

    def echo(name, origin, count):
        x, y = origin[:2]
        return wait(name, lambda _, b: abs(b[0] - x - count * cell) <= 1
                    and abs(b[1] - y) <= 1)

    client.click(541, 210)
    primary = wait("prompt", lambda im, box: prompt_visible(im, box, cell))
    keys("ctrl+2")
    right = wait("right", lambda im, b: b[1] > primary[1] + px(14)
                 and b[0] > px(350) and prompt_visible(im, b, cell))
    keys("p", "w", "d")
    echo("right-draft", right, 3)
    keys("ctrl+3")
    lower = wait("down", lambda im, b: b[1] > px(250) and b[0] > px(350)
                 and prompt_visible(im, b, cell))
    keys("x")
    echo("down-draft", lower, 1)
    client.click(150, 224)
    left = wait("left", lambda im, b: b[0] < px(340) and prompt_visible(im, b, cell))
    keys("l", "s")
    echo("left-draft", left, 2)
    client.click(504, 168)
    echo("right-retained", right, 3)
    client.click(504, 370)
    echo("down-retained", lower, 1)
    # Drag the outer divider and make sure the newly measured right-hand
    # pane accepts further input relative to its own origin.
    client.input(*client.point(350, 232), "mousedown", 1)
    try:
        client.input(*client.point(402, 232), "sleep", .1)
    finally:
        client.input("mouseup", 1)
    moved = wait("resized", lambda im, b: b[0] > lower[0] + px(25)
                 and b[1] > px(250) and im.size == (px(700), px(500)))
    keys("y")
    echo("resized-draft", moved, 1)
    client.click(145, 220)
    echo("primary-retained", left, 2)
    keys("ctrl+shift+w")
    wait("closed-primary", lambda im, b: b[1] < px(210) and b[0] > px(365)
         and abs(b[0] - primary[0] - 3 * cell) <= px(4))
    keys("ctrl+shift+w")
    wait("survivor", lambda im, b: abs(b[0] - primary[0] - 2 * cell) <= 1
         and abs(b[1] - primary[1]) <= 1)
    return frames
