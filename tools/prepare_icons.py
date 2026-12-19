import os
import shutil
from collections import deque
from PIL import Image, ImageDraw, ImageFilter

BRAIN_DIR = r"C:\Users\jahnm\.gemini\antigravity\brain\501defee-187f-4b6a-a333-eeaee237f5f0"
ROOT = r"c:\Users\jahnm\Downloads\Compressed\Fast_Charging_v1\garnet-fas"
DESIGN = os.path.join(ROOT, "design")
RES = os.path.join(ROOT, "android", "app", "src", "main", "res")

NB3_DIR = os.path.join(DESIGN, "nano-banana-3")
CONCEPTS_DIR = os.path.join(DESIGN, "icon-concepts")
FINAL_DIR = os.path.join(DESIGN, "final-icon")
PREVIEWS_DIR = os.path.join(DESIGN, "previews")

for d in [NB3_DIR, CONCEPTS_DIR, FINAL_DIR, PREVIEWS_DIR]:
    os.makedirs(d, exist_ok=True)

sources = {
    "concept_1_faceted_frame.jpg": os.path.join(BRAIN_DIR, "concept_1_faceted_frame_1797078348155.jpg"),
    "concept_2_monolith_pulse.jpg": os.path.join(BRAIN_DIR, "concept_2_monolith_pulse_1797078358467.jpg"),
    "concept_3_octagonal_scheduler.jpg": os.path.join(BRAIN_DIR, "concept_3_octagonal_scheduler_1797078368650.jpg"),
    "final_garnet_fg_source.jpg": os.path.join(BRAIN_DIR, "final_garnet_fg_source_1797078454314.jpg"),
}

for name, src in sources.items():
    if os.path.exists(src):
        shutil.copy2(src, os.path.join(NB3_DIR, name))
        if name.startswith("concept_"):
            shutil.copy2(src, os.path.join(CONCEPTS_DIR, name))

# Load final Nano Banana 3 artwork and convert to 1024x1024 RGBA with clean flood-fill transparency
img = Image.open(sources["final_garnet_fg_source.jpg"]).convert("RGBA")
img = img.resize((1024, 1024), Image.Resampling.LANCZOS)
w, h = img.size
px = img.load()

# Sample corner background color
bg_samples = [px[4, 4][:3], px[w - 5, 4][:3], px[4, h - 5][:3], px[w - 5, h - 5][:3]]
bg_r = sum(c[0] for c in bg_samples) / 4.0
bg_g = sum(c[1] for c in bg_samples) / 4.0
bg_b = sum(c[2] for c in bg_samples) / 4.0

def color_dist(rgb):
    return ((rgb[0] - bg_r) ** 2 + (rgb[1] - bg_g) ** 2 + (rgb[2] - bg_b) ** 2) ** 0.5

# BFS flood-fill from image edges to locate exterior background (preserves dark interior facets!)
visited = bytearray(w * h)
is_bg = bytearray(w * h)
q = deque()
for x in range(w):
    q.append((x, 0))
    q.append((x, h - 1))
for y in range(h):
    q.append((0, y))
    q.append((w - 1, y))

THRESHOLD = 26.0
while q:
    x, y = q.popleft()
    idx = y * w + x
    if visited[idx]:
        continue
    visited[idx] = 1
    r, g, b, _ = px[x, y]
    if color_dist((r, g, b)) <= THRESHOLD:
        is_bg[idx] = 1
        if x > 0 and not visited[idx - 1]:
            q.append((x - 1, y))
        if x + 1 < w and not visited[idx + 1]:
            q.append((x + 1, y))
        if y > 0 and not visited[idx - w]:
            q.append((x, y - 1))
        if y + 1 < h and not visited[idx + w]:
            q.append((x, y + 1))

# Build alpha mask and softly feather 1.2px edge for anti-aliased launcher edges
alpha_mask = Image.new("L", (w, h), 255)
apx = alpha_mask.load()
for y in range(h):
    row = y * w
    for x in range(w):
        if is_bg[row + x]:
            apx[x, y] = 0

alpha_mask = alpha_mask.filter(ImageFilter.GaussianBlur(radius=0.8))
img.putalpha(alpha_mask)

fg_out = os.path.join(FINAL_DIR, "ic_launcher_foreground.png")
img.save(fg_out, "PNG")

# Create adaptive foreground resource inside Android res/drawable-xxxhdpi/ (432x432 = 108dp * 4)
old_nodpi = os.path.join(RES, "drawable-nodpi", "ic_launcher_foreground.png")
if os.path.exists(old_nodpi):
    os.remove(old_nodpi)
drawable_xxxhdpi = os.path.join(RES, "drawable-xxxhdpi")
os.makedirs(drawable_xxxhdpi, exist_ok=True)
fg_432 = img.resize((432, 432), Image.Resampling.LANCZOS)
fg_432.save(os.path.join(drawable_xxxhdpi, "ic_launcher_foreground.png"), "PNG", optimize=True)

# Compose full 1024x1024 legacy composite icon on deep graphite background (#12151C)
bg_layer = Image.new("RGBA", (1024, 1024), (18, 21, 28, 255))
composite = Image.alpha_composite(bg_layer, img)
composite.save(os.path.join(FINAL_DIR, "garnet_fas_icon_1024.png"), "PNG")

# Generate mipmap PNGs (legacy ic_launcher & ic_launcher_round)
mipmaps = {
    "mipmap-mdpi": 48,
    "mipmap-hdpi": 72,
    "mipmap-xhdpi": 96,
    "mipmap-xxhdpi": 144,
    "mipmap-xxxhdpi": 192,
}
for folder, size in mipmaps.items():
    mdir = os.path.join(RES, folder)
    os.makedirs(mdir, exist_ok=True)
    # Rounded-square legacy icon
    sq = composite.resize((size, size), Image.Resampling.LANCZOS)
    sq_mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(sq_mask).rounded_rectangle([0, 0, size - 1, size - 1], radius=int(size * 0.22), fill=255)
    sq_out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    sq_out.paste(sq, (0, 0), sq_mask)
    sq_out.save(os.path.join(mdir, "ic_launcher.png"), "PNG")

    # Round icon
    rd_mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(rd_mask).ellipse([0, 0, size - 1, size - 1], fill=255)
    rd_out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    rd_out.paste(sq, (0, 0), rd_mask)
    rd_out.save(os.path.join(mdir, "ic_launcher_round.png"), "PNG")

# Build preview sheet (Circle, Squircle, Rounded Square, Small 48px)
sheet = Image.new("RGBA", (1200, 420), (15, 17, 22, 255))
# Crop central 72% (adaptive viewport of 108dp canvas -> 72dp visible)
crop_pad = int(1024 * 0.14)
adaptive_view = composite.crop((crop_pad, crop_pad, 1024 - crop_pad, 1024 - crop_pad)).resize((220, 220), Image.Resampling.LANCZOS)

# 1. Circle
c_mask = Image.new("L", (220, 220), 0)
ImageDraw.Draw(c_mask).ellipse([0, 0, 219, 219], fill=255)
sheet.paste(adaptive_view, (70, 90), c_mask)

# 2. Rounded Square
r_mask = Image.new("L", (220, 220), 0)
ImageDraw.Draw(r_mask).rounded_rectangle([0, 0, 219, 219], radius=52, fill=255)
sheet.paste(adaptive_view, (350, 90), r_mask)

# 3. Squircle-like high-radius
s_mask = Image.new("L", (220, 220), 0)
ImageDraw.Draw(s_mask).rounded_rectangle([0, 0, 219, 219], radius=82, fill=255)
sheet.paste(adaptive_view, (630, 90), s_mask)

# 4. Small launcher sizes (96px & 48px)
small96 = adaptive_view.resize((96, 96), Image.Resampling.LANCZOS)
m96 = Image.new("L", (96, 96), 0)
ImageDraw.Draw(m96).ellipse([0, 0, 95, 95], fill=255)
sheet.paste(small96, (930, 110), m96)

small48 = adaptive_view.resize((48, 48), Image.Resampling.LANCZOS)
m48 = Image.new("L", (48, 48), 0)
ImageDraw.Draw(m48).ellipse([0, 0, 47, 47], fill=255)
sheet.paste(small48, (1060, 134), m48)

sheet.save(os.path.join(PREVIEWS_DIR, "icon_preview_sheet.png"), "PNG")
print("Icon pipeline complete:", fg_out)
