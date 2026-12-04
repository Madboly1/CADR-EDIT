# Map data

Vector data for the Map panel's built-in basemap. Everything here is bundled with the app, so the
map draws with no network, no API key and no per-use cost.

Source: [Natural Earth](https://www.naturalearthdata.com/), public domain. Natural Earth asks for no
attribution and allows commercial use and modification; we record the source and version anyway.

| File | Dataset | Natural Earth version | Size |
|---|---|---|---|
| `land_50m.json` | `ne_50m_land` | 4.1.0 | ~190 KB |
| `land_110m.json` | `ne_110m_land` | 4.1.0 | ~65 KB |
| `places_50m.json` | `ne_50m_populated_places` | 5.1.2 | ~163 KB |

Two scales of the same land layer: 110m for a world view, 50m once the map is zoomed in. The
renderer picks the scale from the zoom, so a world map never pays for the 50m detail.

## Format

Coordinates are WGS84 degrees (lon, lat), and each ring is one flat array:

```json
{"dataset": "ne_50m_land", "version": "4.1.0", "rings": [[lon, lat, lon, lat, ...], ...]}
```

* `rings` are the land polygons' outlines. Fill them with the **even-odd** rule, so a ring inside
  another ring reads as a hole, and stroke the same rings for the coastline. Land and coastline are
  one dataset here: the outline of a land polygon *is* the coastline, so a separate coastline layer
  would duplicate every point.
* `places_50m.json` holds 1251 cities: `name`, `ascii` (for search), `country`, `lon`, `lat`,
  `population` (Natural Earth `POP_MAX`), `rank` (Natural Earth `SCALERANK`, smaller is more
  prominent) and `capital`. Sorted by population, largest first.

## Regenerating

```sh
mkdir -p /tmp/ne && cd /tmp/ne
for f in 50m/physical/ne_50m_land 110m/physical/ne_110m_land 50m/cultural/ne_50m_populated_places; do
  curl -LO "https://naciscdn.org/naturalearth/$f.zip" && unzip -o "$(basename $f).zip" -d "$(basename $f)"
done
python3 -m pip install pyshp
python3 build_map_data.py /tmp/ne .
```

`build_map_data.py` holds the tolerances: the 50m land is simplified with Douglas-Peucker at 0.08°
and rounded to two decimals (about a kilometre), which is finer than the error the simplification
already introduces at the scale 50m data is drawn for. The 110m land is kept whole and rounded to two
decimals. Each `<dataset>.VERSION.txt` from the download is copied into the JSON's `version` field.

## What is not here yet

* **Rivers and lakes** (`ne_50m_rivers_lake_centerlines`, `ne_50m_lakes`). Without them the Nile and
  Lake Nasser are missing from an Egypt map, which is noticeable. This is the first layer to add if
  the approved design wants inland water.
* **Country borders** (`ne_50m_admin_0_boundary_lines_land`). The plan keeps borders as an optional
  layer, off by default. Natural Earth draws *de facto* boundaries, so turning them on is a
  presentation choice, not a neutral one, and the layer stays optional for that reason.
* **Localised place names.** The 50m populated places carry Latin transliterations only ("Bur Said",
  not "بور سعيد"), and 1251 cities worldwide means roughly a handful per country. A place-name
  search in Arabic needs a name table of our own on top of this data; the coordinates and the map
  itself are unaffected.
