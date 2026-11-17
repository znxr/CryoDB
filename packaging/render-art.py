#!/usr/bin/env python3
import base64
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
LOGO = "data:image/png;base64," + base64.b64encode(
    (ROOT / "assets/linux/dev.cryo.Cryo.png").read_bytes()
).decode()
FONT = "Geist, 'Segoe UI', 'Helvetica Neue', Arial, sans-serif"


def render(svg, width, target):
    with tempfile.NamedTemporaryFile("w", suffix=".svg", delete=False) as handle:
        handle.write(svg)
    png = target.with_suffix(".png")
    subprocess.run(["rsvg-convert", "-w", str(width), handle.name, "-o", str(png)], check=True)
    if target.suffix == ".bmp":
        subprocess.run(["magick", str(png), "-alpha", "off", f"BMP3:{target}"], check=True)
        png.unlink()


def mac_background():
    svg = (ROOT / "packaging/macos/background.svg").read_text()
    svg = svg.replace("../../assets/linux/dev.cryo.Cryo.png", LOGO)
    render(svg, 660, ROOT / "packaging/macos/background.png")
    render(svg, 1320, ROOT / "packaging/macos/background@2x.png")


def wizard_side():
    return f"""<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="164" height="314" viewBox="0 0 164 314">
  <defs>
    <linearGradient id="base" x1="0" y1="0" x2="0.6" y2="1">
      <stop offset="0" stop-color="#151722"/><stop offset="1" stop-color="#0a0c10"/>
    </linearGradient>
    <radialGradient id="glow" cx="82" cy="118" r="120" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="#8f72ff" stop-opacity="0.42"/>
      <stop offset="0.6" stop-color="#6a4cf0" stop-opacity="0.08"/>
      <stop offset="1" stop-color="#6a4cf0" stop-opacity="0"/>
    </radialGradient>
    <pattern id="dots" width="14" height="14" patternUnits="userSpaceOnUse">
      <circle cx="1" cy="1" r="0.8" fill="#ffffff" fill-opacity="0.045"/>
    </pattern>
  </defs>
  <rect width="164" height="314" fill="url(#base)"/>
  <rect width="164" height="314" fill="url(#dots)"/>
  <rect width="164" height="314" fill="url(#glow)"/>
  <circle cx="82" cy="118" r="58" fill="none" stroke="#8f72ff" stroke-opacity="0.25"/>
  <circle cx="82" cy="118" r="72" fill="none" stroke="#8f72ff" stroke-opacity="0.09"/>
  <image xlink:href="{LOGO}" x="36" y="72" width="92" height="92"/>
  <text x="82" y="220" text-anchor="middle" font-family="{FONT}" font-size="26" font-weight="600" fill="#f2f3f7">Cryo</text>
  <text x="82" y="240" text-anchor="middle" font-family="{FONT}" font-size="8.6" fill="#a9adbb" letter-spacing="1.1">FAST DATABASE CLIENT</text>
  <rect x="66" y="286" width="32" height="2.5" rx="1.25" fill="#8f72ff"/>
</svg>"""


def wizard_small():
    return f"""<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="55" height="55" viewBox="0 0 55 55">
  <defs><radialGradient id="glow" cx="27" cy="27" r="34" gradientUnits="userSpaceOnUse">
    <stop offset="0" stop-color="#3a2d7a"/><stop offset="1" stop-color="#0f1118"/></radialGradient></defs>
  <rect width="55" height="55" fill="url(#glow)"/>
  <image xlink:href="{LOGO}" x="6" y="6" width="43" height="43"/>
</svg>"""


def main():
    mac_background()
    windows = ROOT / "packaging/windows"
    render(wizard_side(), 164, windows / "wizard.bmp")
    render(wizard_side(), 328, windows / "wizard@2x.bmp")
    render(wizard_small(), 55, windows / "wizard-small.bmp")
    render(wizard_small(), 110, windows / "wizard-small@2x.bmp")


if __name__ == "__main__":
    main()
