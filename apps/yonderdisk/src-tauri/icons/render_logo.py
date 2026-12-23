"""Render the 彼盘 mark into the Tauri icon set."""

from PIL import Image, ImageDraw

ACCENT = (224, 122, 47, 255)
CREAM = (255, 246, 232, 255)
FAR = (232, 176, 122, 255)
FAR_TOP = (255, 220, 184, 255)
HOLE = (176, 84, 24, 255)
EDGE = (168, 78, 22, 255)


def rounded_tile(size: int) -> Image.Image:
    image = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)
    radius = max(3, round(size * 0.22))
    draw.rounded_rectangle((0, 0, size - 1, size - 1), radius=radius, fill=ACCENT)
    return image


def disk(draw: ImageDraw.ImageDraw, cx, top, rx, ry, height, fill, top_fill, edge=None):
    box_bottom = (cx - rx, top + height - ry, cx + rx, top + height + ry)
    box_top = (cx - rx, top - ry, cx + rx, top + ry)
    if edge is not None:
        grow = 1 if rx < 20 else 2
        draw.ellipse(
            (box_bottom[0] - grow, box_bottom[1] - grow, box_bottom[2] + grow, box_bottom[3] + grow),
            fill=edge,
        )
        draw.rectangle((cx - rx - grow, top, cx + rx + grow, top + height), fill=edge)
        draw.ellipse(
            (box_top[0] - grow, box_top[1] - grow, box_top[2] + grow, box_top[3] + grow),
            fill=edge,
        )
    draw.ellipse(box_bottom, fill=fill)
    draw.rectangle((cx - rx, top, cx + rx, top + height), fill=fill)
    draw.ellipse(box_top, fill=top_fill)


def layout(size: int):
    if size <= 16:
        return {
            "far": (10, 3, 4, 2, 3),
            "near": (6, 7, 5, 2, 4),
            "hole": None,
            "edge": True,
        }
    if size <= 24:
        return {
            "far": (15, 4, 6, 2, 5),
            "near": (9, 10, 7, 3, 6),
            "hole": (2, 1),
            "edge": True,
        }
    if size <= 32:
        return {
            "far": (20, 5, 8, 3, 6),
            "near": (12, 14, 10, 4, 8),
            "hole": (3, 1),
            "edge": True,
        }
    if size <= 48:
        return {
            "far": (30, 8, 12, 4, 9),
            "near": (18, 20, 15, 6, 12),
            "hole": (4, 2),
            "edge": True,
        }
    scale = size / 256
    return {
        "far": tuple(round(v * scale) for v in (162, 70, 50, 18, 42)),
        "near": tuple(round(v * scale) for v in (100, 116, 68, 24, 56)),
        "hole": (max(3, round(16 * scale)), max(2, round(6 * scale))),
        "edge": size <= 64,
    }


def draw_mark(size: int) -> Image.Image:
    image = rounded_tile(size)
    draw = ImageDraw.Draw(image)
    spec = layout(size)
    edge = EDGE if spec["edge"] else None
    fx, fy, frx, fry, fh = spec["far"]
    nx, ny, nrx, nry, nh = spec["near"]
    disk(draw, fx, fy, frx, fry, fh, FAR, FAR_TOP, edge)
    disk(draw, nx, ny, nrx, nry, nh, CREAM, CREAM, edge)
    if spec["hole"] is not None:
        hx, hy = spec["hole"]
        draw.ellipse((nx - hx, ny - hy, nx + hx, ny + hy), fill=HOLE)
    return image


def main() -> None:
    root = __file__.replace("\\", "/").rsplit("/", 1)[0]
    for name, size in {"32x32.png": 32, "128x128.png": 128, "128x128@2x.png": 256}.items():
        draw_mark(size).save(f"{root}/{name}")
    frames = [draw_mark(size) for size in (16, 24, 32, 48, 64, 128, 256)]
    frames[-1].save(
        f"{root}/icon.ico",
        sizes=[(frame.width, frame.height) for frame in frames],
        append_images=frames[:-1],
    )


if __name__ == "__main__":
    main()
