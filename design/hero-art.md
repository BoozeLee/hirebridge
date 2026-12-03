# Hero art for the Showdown landing page

The page works without this image: until it exists, the hero shows a lit felt
stage with the claim card on it. When you have the art, follow "Adding the
image" at the bottom.

## Settings (Leonardo)

- Model: **Lucid Origin** (first choice) or **Phoenix 1.0**
- Aspect ratio: **16:9**, e.g. 1824 × 1024, or the widest size your plan allows
- Number of images: 4, then pick the one with the cleanest empty left side
- Paste the negative prompt below into the negative prompt field, if your
  model shows one

## Prompt A: "The Fold" (recommended)

Cinematic overhead shot of a high-stakes poker table at midnight, deep emerald
green felt lit by a single hard spotlight from above. In the right third of the
frame, one oversized playing card hangs mid-flip in the air, its face blank
bone-white with a single glowing emerald check mark where the suit should be.
Around it, a storm of blank paper sheets is tearing apart and turning into
glowing embers and drifting smoke, as if every bluff at the table is burning
at once. A few crimson and white poker chips scattered on the felt, one chip
tipping over its edge. Volumetric light, floating dust, shallow depth of field,
high-contrast chiaroscuro, editorial magazine cover photography, 35mm,
ultra-detailed felt texture. The left two thirds of the frame fall away into
dark, quiet, softly textured felt with no objects: clean negative space for a
headline. Palette: emerald green, crimson red, bone white, near-black.

## Prompt B: "The Monolith" (bolder, for a second try)

A monumental playing card standing upright like a black-granite monolith on an
endless emerald felt plain at dusk, cracked straight down the middle, blinding
white light bursting through the crack with a glowing emerald check mark at its
heart. Tiny silhouetted figures at its base look up at it, long shadows
stretching across the felt. Shards of blank paper float upward into a
crimson-tinted sky like ash. Epic scale, low camera angle, cinematic
widescreen, volumetric god rays, film grain, surreal and quiet. Keep the left
third of the frame empty dark sky for a headline. Palette: emerald green,
crimson, bone white, near-black.

## Negative prompt (both)

text, letters, words, numbers, writing on paper, watermark, signature, logo,
brand, card ranks, card suits, casino signage, neon, purple, faces, hands,
fingers, blurry, low quality, oversaturated, cartoon

Why these exclusions: image models scribble fake text on paper and cards,
which looks cheap behind a real headline, and hands are where they fail most.
No faces also keeps the art from looking like any real person.

## Adding the image

1. Export as JPG or WebP, about 2000 px wide and under 400 KB.
2. Save it as `site/assets/img/hero.jpg` (or `.webp`).
3. In `site/_config.yml`, set `hero_image: /assets/img/hero.jpg`.
4. Commit and push to `main`; the Pages workflow redeploys the site.

The image sits behind the claim card on the right of the hero, darkened at the
edges so the card stays readable, so any composition with its subject on the
right works.
