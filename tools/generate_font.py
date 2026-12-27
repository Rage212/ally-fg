"""Generate a monospace alpha atlas for the GPU HUD (no runtime font dependency)."""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont
import sys
root=Path(__file__).resolve().parents[1]
font = ImageFont.truetype(sys.argv[1],22)
im=Image.new("L",(384,192))
d=ImageDraw.Draw(im)
for n in range(96):
    ch=chr(n+32)
    x=(n%16)*24; y=(n//16)*32
    b=font.getbbox(ch)
    d.text((x+(24-(b[2]-b[0]))/2-b[0],y+3),ch,font=font,fill=255)
(root/"assets/ui-font.r8").write_bytes(im.tobytes())
