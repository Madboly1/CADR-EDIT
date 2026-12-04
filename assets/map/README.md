# Map data

Vector data for the Map panel's built-in basemap. Everything here is bundled with the app, so the
map draws with no network, no API key and no per-use cost.

Source: [Natural Earth](https://www.naturalearthdata.com/), public domain. Natural Earth asks for no
attribution and allows commercial use and modification; we record the source and version anyway.

| File | Dataset | Natural Earth version | Size |
|---|---|---|---|
| `land_50m.json` | `ne_50m_land` | 4.1.0 | ~190 KB |
| `land_110m.json` | `ne_110m_land` | 4.1.0 | ~65 KB |
| `lakes_50m.json` | `ne_50m_lakes` | 5.0.0 | ~182 KB |
| `rivers_50m.json` | `ne_50m_rivers_lake_centerlines` | 5.0.0 | ~189 KB |
| `places_50m.json` | `ne_50m_populated_places` + Egypt from `ne_10m_populated_places` | 5.1.2 | ~182 KB |

Two scales of the land layer: 110m for a world view, 50m once the map is zoomed in. The renderer
picks the scale from the zoom, so a world map never pays for the 50m detail. Water and places are
50m only.

## Format

Coordinates are WGS84 degrees (lon, lat), and each ring or line is one flat array:

```json
{"dataset": "ne_50m_land", "version": "4.1.0", "rings": [[lon, lat, lon, lat, ...], ...]}
```

* `land_*.json`: `rings` are the land polygons' outlines. Fill them with the **even-odd** rule, so a
  ring inside another ring reads as a hole, and stroke the same rings for the coastline. Land and
  coastline are one dataset here: the outline of a land polygon *is* the coastline, so a separate
  coastline layer would duplicate every point.
* `lakes_50m.json`: `lakes[]` each hold `name`, `nameAr`, `rank` and `rings` in the same flat form.
  Fill them with the map's sea colour and stroke them lightly; that is what makes Lake Nasser and the
  Delta lagoons read as water rather than as holes. Clip the whole water layer to the land polygons,
  because at 50m the river mouths sit slightly past the simplified coastline.
* `rivers_50m.json`: `rivers[]` each hold `name`, `nameAr`, `kind` (`River` or `Lake Centerline`),
  `rank` and `line`. Draw by `rank`: 1 is the Nile, the Amazon, the Mississippi. A sensible ramp is
  3.0 px at rank 1 down to 0.9 px at rank 6 and below.
* `places_50m.json`: 1286 cities, sorted by population, largest first. `name` is the English display
  name (Natural Earth `NAME_EN`), `ascii` an alternate spelling for search, `nameAr` the Arabic name,
  plus `country`, `lon`, `lat`, `population` (`POP_MAX`), `rank` (`SCALERANK`) and `capital`.
  Search should match `name`, `ascii` and `nameAr`, so "Cairo", "القاهرة" and "Bur Said" all find
  their city.

## Names

Natural Earth ships Arabic names for every place, lake and river (`NAME_AR` / `name_ar`), so the
Arabic table is theirs, not ours. It is not perfect: `build_map_data.py` carries a short corrections
table for the errors we found (`El Mansura` came through as `sharkia`, `Giza` as `مدينة الجيزة`) and
uses `NAME_EN` for the English display name, which fixes `Bur Said` to `Port Said` while keeping the
old spelling as a search alias.

Egypt has only four cities in the 50m set, so all Egyptian cities come from the 10m set as well (42
in total). `Sharm El Sheikh` is not in either set and is added by hand, marked `"manual": true`.

Country names stay English for now: Arabic country names are a separate table we have not built.

## Regenerating

```sh
mkdir -p /tmp/ne && cd /tmp/ne
for f in 50m/physical/ne_50m_land 110m/physical/ne_110m_land 50m/physical/ne_50m_lakes \
         50m/physical/ne_50m_rivers_lake_centerlines 50m/cultural/ne_50m_populated_places \
         10m/cultural/ne_10m_populated_places; do
  curl -LO "https://naciscdn.org/naturalearth/$f.zip" && unzip -o "$(basename $f).zip" -d "$(basename $f)"
done
python3 -m pip install pyshp
python3 build_map_data.py /tmp/ne .
```

`build_map_data.py` holds the tolerances: land at 0.08°, lakes at 0.01° (their shapes are thin and
spiky and fall apart if simplified harder), rivers at 0.03°. Coordinates are rounded to two decimals,
about a kilometre, which is finer than the error the simplification already introduces at the scale
each dataset is drawn for. Each `<dataset>.VERSION.txt` from the download is copied into the JSON's
`version` field.

## What is not here yet

* **Country borders** (`ne_50m_admin_0_boundary_lines_land`). The plan keeps borders as an optional
  layer, off by default. Natural Earth draws *de facto* boundaries, so turning them on is a
  presentation choice, not a neutral one, and the layer stays optional for that reason.
* **Arabic country names**, and Arabic for the place names Natural Earth leaves in Latin script.
* **A 10m land layer** for city-scale zooms. 50m is the right scale for a country or a region; a map
  zoomed into a city needs finer data than this.
