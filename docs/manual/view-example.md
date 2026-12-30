This page opens a saved example of the field of [sky.fits](../sky.fits), the Legacy Surveys cutout of this site.

[Open the offline view of sky.fits](../examples/view/sky.html)

To inspect **all measured sources** with match status, offsets and contributing services, [open the field analysis](../examples/view/field.html) of the same exposure. [How to read the evidence](field-guide.html#inspect-the-real-sky).

The first example is **one static file** made with `astrocrab view sky.fits --catalogue field.json --identify d6.json`. The page makes no request when
it opens or when you click: its content security policy (`default-src 'none'`) makes the browser refuse any. Your own images never
come to this site. This example is only the one that is already published here.

## What was calculated beforehand

- The 72 detections of `astrocrab detect`, with the image as a picture.
- A catalogue of 239 objects that `annotate` saved on 26 December 2026. One catalogue service did not answer, and the page repeats that.
- The `identify` report of source d6 (NED lists COSMOS 1622959 at 0.15 arcseconds and COSMOS 1622958 at 1.42 arcseconds as two objects).

## What you do in the page

Choose a source from the list or click a pixel. The page shows the sky position of the pixel (interpolated from a grid of the image's own
WCS, checked to 0.02 pixel), what was measured, and what the saved catalogue lists nearby. It prints the `astrocrab identify` command
for that pixel. **Copy command** copies it. Run that command in a terminal with Astrocrab installed to ask the services. This is the
step the page never takes by itself.

## What the page is not

It is not the [desktop viewer](desktop.html) and it does not classify anything. A detection and a catalogue object closer than the
matching radius are shown as a coincidence of positions. A mark that only a catalogue lists says nothing about what is there.

Image credit: [Legacy Surveys / D. Lang (Perimeter Institute)](https://www.legacysurvey.org/acknowledgment/), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), cut to 256 × 256 pixels from DR10, band r. The page shows a contrast stretch and marks added by Astrocrab, and carries the credit in its footer. Catalogue
records are credited to their services inside the page.
