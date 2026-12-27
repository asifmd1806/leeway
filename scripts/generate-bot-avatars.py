"""Recreate the original bundled portraits (Python 3 and Inkscape)."""
from pathlib import Path
from tempfile import TemporaryDirectory
import subprocess

ROOT = Path(__file__).resolve().parents[1] / "apps/desktop/ui/public/bot-avatars"
ROOT.mkdir(parents=True, exist_ok=True)
# Name, light and dark hues, face shape, and unique adornments.
DESIGNS = [
    ("atlas", "#bfecff", "#2876ca", '<rect x="29" y="52" width="198" height="155" rx="49"/>', '<path d="M127 52V28" stroke="#397cc0" stroke-width="14" stroke-linecap="round"/><circle cx="127" cy="25" r="12" fill="#8decff"/>'),
    ("lumen", "#b5ffef", "#169e9f", '<ellipse cx="128" cy="133" rx="96" ry="82"/>', '<path d="M96 53 78 28M160 53 178 28" stroke="#188e91" stroke-width="10" stroke-linecap="round"/><circle cx="77" cy="26" r="9" fill="#9dfbee"/><circle cx="179" cy="26" r="9" fill="#9dfbee"/>'),
    ("ember", "#ffdb9f", "#e36538", '<path d="M128 37 212 77Q228 82 228 100V164Q228 183 211 193L144 222Q128 232 112 222L45 193Q28 183 28 164V100Q28 82 44 77Z"/>', '<path d="M39 75Q18 59 35 42Q44 55 54 58M217 75Q238 59 221 42Q212 55 202 58" fill="#ff9b60"/>'),
    ("sprout", "#dcffae", "#6aa63e", '<rect x="35" y="68" width="186" height="144" rx="64"/>', '<path d="M128 82Q76 31 97 24Q127 22 128 60Q131 25 174 17Q181 49 128 82Z" fill="#8ad64d" stroke="#488c39" stroke-width="5"/>'),
    ("orbit", "#fcfaff", "#889bdc", '<circle cx="128" cy="128" r="96"/>', '<ellipse cx="128" cy="132" rx="122" ry="32" transform="rotate(-32 128 132)" stroke="#a8c4ff" stroke-width="7" fill="none"/>'),
    ("echo", "#e8ceff", "#7854ba", '<rect x="44" y="54" width="168" height="158" rx="58"/>', '<path d="M28 132V116Q28 28 128 28Q228 28 228 116V132" fill="none" stroke="#583b99" stroke-width="14"/><rect x="15" y="113" width="32" height="65" rx="15" fill="#bb91ef"/><rect x="209" y="113" width="32" height="65" rx="15" fill="#bb91ef"/>'),
    ("prism", "#efd6ff", "#8d61cf", '<path d="M128 28 211 68 231 152 190 207 66 207 25 152 45 68Z"/>', '<path d="M128 28 152 73 211 68M128 28 104 73 45 68M25 152 66 207 84 184M231 152 190 207 172 184" stroke="#c6a0f4" stroke-width="5" fill="none"/>'),
    ("bolt", "#fff6af", "#daa231", '<path d="M70 43H186L224 91V170L186 211H70L32 170V91Z"/>', '<path d="M137 24 106 65H130L119 91 159 49H136Z" fill="#fff5a3" stroke="#be8825" stroke-width="5" stroke-linejoin="round"/>'),
]
for name, light, dark, outline, detail in DESIGNS:
    eye = '<circle cx="128" cy="128" r="29" fill="#111e3c"/><circle cx="128" cy="128" r="19" fill="#8ef2ff"/><circle cx="121" cy="120" r="6" fill="#fff"/>' if name == "orbit" else '<rect x="77" y="113" width="24" height="37" rx="12" fill="#a2f8ff"/><rect x="155" y="113" width="24" height="37" rx="12" fill="#a2f8ff"/><path d="M115 162Q128 172 141 162" fill="none" stroke="#a2f8ff" stroke-width="6" stroke-linecap="round"/><circle cx="85" cy="121" r="5" fill="white"/><circle cx="163" cy="121" r="5" fill="white"/>'
    svg = f"""<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">
<defs><linearGradient id="shell" x1="0" y1="0" x2="1" y2="1"><stop stop-color="{light}"/><stop offset=".48" stop-color="{light}"/><stop offset="1" stop-color="{dark}"/></linearGradient><linearGradient id="glass" x1="0" y1="0" x2=".5" y2="1"><stop stop-color="#344963"/><stop offset="1" stop-color="#101b32"/></linearGradient><radialGradient id="shade"><stop stop-color="#122343" stop-opacity=".25"/><stop offset="1" stop-color="#122343" stop-opacity="0"/></radialGradient></defs>
<ellipse cx="128" cy="225" rx="88" ry="15" fill="url(#shade)"/>
<g fill="url(#shell)" stroke="{dark}" stroke-width="3">{outline}</g>
{detail}
<rect x="53" y="88" width="150" height="95" rx="40" fill="{dark}" opacity=".7"/>
<rect x="57" y="91" width="142" height="86" rx="36" fill="url(#glass)" stroke="#ffffff" stroke-opacity=".45" stroke-width="2"/>
<path d="M73 109Q128 86 181 109" fill="none" stroke="#ffffff" stroke-opacity=".18" stroke-width="6" stroke-linecap="round"/>
{eye}
<path d="M56 194Q128 215 200 194" stroke="#ffffff" stroke-opacity=".28" stroke-width="5" fill="none" stroke-linecap="round"/>
</svg>"""
    with TemporaryDirectory() as tmp:
        src = Path(tmp) / f"{name}.svg"
        src.write_text(svg)
        subprocess.run(["inkscape", str(src), "--export-background-opacity=0", f"--export-filename={ROOT / (name + '.png')}"], check=True)
