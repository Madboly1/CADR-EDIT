"""Build the map data Kadr bundles, from Natural Earth shapefiles.

Natural Earth (https://www.naturalearthdata.com/) is public domain: no attribution is
required, and commercial use and modification are allowed. This script is the record of how
`assets/map/*.json` was produced, so the same inputs reproduce the same files byte for byte.

Usage:
    python3 build_map_data.py NE_DIR OUT_DIR

NE_DIR holds the unzipped Natural Earth directories:
    ne_50m_land/ne_50m_land.shp
    ne_110m_land/ne_110m_land.shp
    ne_50m_lakes/ne_50m_lakes.shp
    ne_50m_rivers_lake_centerlines/ne_50m_rivers_lake_centerlines.shp
    ne_50m_populated_places/ne_50m_populated_places.shp
    ne_10m_populated_places/ne_10m_populated_places.shp     (Egyptian cities only, see places())
Download them from https://naciscdn.org/naturalearth/{10m,50m,110m}/{physical,cultural}/<name>.zip
and keep each <name>.VERSION.txt beside the .shp: its contents are written into the JSON.

Requires pyshp (`python3 -m pip install pyshp`).
"""

import json
import math
import pathlib
import sys

import shapefile

# dataset, shape kind, Douglas-Peucker tolerance in degrees, coordinate decimals, smallest kept ring
LAND_LAYERS = [
    ("ne_50m_land", "poly", 0.08, 2, 4),
    ("ne_110m_land", "poly", 0.0, 2, 3),
]
LAKE_LAYER = ("ne_50m_lakes", 0.01, 2, 4)
RIVER_LAYER = ("ne_50m_rivers_lake_centerlines", 0.03, 2, 3)
PLACES_50M = "ne_50m_populated_places"
PLACES_10M = "ne_10m_populated_places"
# Egyptian cities are only four in the 50m set, so they come from the 10m set as well.
PLACES_EXTRA_COUNTRY = "Egypt"

# Natural Earth's own Arabic is good but not perfect; these are the errors we know about, keyed by
# the dataset's NAME. Everything else is used as published.
NAME_AR_FIXES = {
    "El Mansura": "المنصورة",
    "Giza": "الجيزة",
    "El Kharga": "الخارجة",
}
# The same for the English display name, where Natural Earth's NAME_EN is wrong.
NAME_FIXES = {
    "El Mansura": "El Mansoura",
}

# Cities the Natural Earth sets do not carry, added by hand: coordinates from the city's own
# Wikipedia coordinates, rounded to four decimals. `manual: true` marks them in the file.
MANUAL_PLACES = [
    {"name": "Sharm El Sheikh", "ascii": "Sharm el Sheikh", "nameAr": "شرم الشيخ", "country": "Egypt", "lon": 34.33, "lat": 27.9158, "population": 73000, "rank": 8, "capital": False, "manual": True},
]


def douglas_peucker(points, tolerance):
    """Drop the points that sit within `tolerance` degrees of the line they lie on."""
    if len(points) < 3:
        return points
    x0, y0 = points[0]
    x1, y1 = points[-1]
    dx, dy = x1 - x0, y1 - y0
    length = math.hypot(dx, dy)
    worst, at = -1.0, 0
    for i in range(1, len(points) - 1):
        px, py = points[i]
        distance = abs(dy * px - dx * py + x1 * y0 - y1 * x0) / length if length else math.hypot(px - x0, py - y0)
        if distance > worst:
            worst, at = distance, i
    if worst <= tolerance:
        return [points[0], points[-1]]
    return douglas_peucker(points[: at + 1], tolerance)[:-1] + douglas_peucker(points[at:], tolerance)


def flat(points, decimals):
    """One [lon, lat, lon, lat, ...] array per ring, rounded, without repeated neighbours."""
    out = []
    last = None
    for x, y in points:
        here = (round(x, decimals), round(y, decimals))
        if here != last:
            out.extend(here)
            last = here
    return out


def rings_of(shape):
    bounds = list(shape.parts) + [len(shape.points)]
    return [shape.points[bounds[i] : bounds[i + 1]] for i in range(len(bounds) - 1)]


def version_of(shp):
    side = shp.with_suffix(".VERSION.txt")
    return side.read_text().strip() if side.exists() else "unknown"


def read(name, ne_dir):
    return shapefile.Reader(str(ne_dir / name / f"{name}.shp"))


def land(ne_dir, dataset, tolerance, decimals, smallest):
    reader = read(dataset, ne_dir)
    rings = []
    for shape in reader.shapes():
        for ring in rings_of(shape):
            simplified = flat(douglas_peucker(ring, tolerance), decimals)
            if len(simplified) >= smallest * 2:
                rings.append(simplified)
    return {
        "dataset": dataset,
        "source": "Natural Earth, land polygons (naturalearthdata.com), public domain",
        "version": version_of(ne_dir / dataset / f"{dataset}.shp"),
        "simplified": {"method": "Douglas-Peucker", "tolerance_deg": tolerance, "decimals": decimals, "smallest_ring_points": smallest},
        "note": "rings are [lon, lat, lon, lat, ...] in WGS84 degrees; fill with the even-odd rule; stroke the same rings for the coastline",
        "rings": rings,
    }


def lakes(ne_dir):
    dataset, tolerance, decimals, smallest = LAKE_LAYER
    reader = read(dataset, ne_dir)
    shapes = reader.shapes()
    records = [r.as_dict() for r in reader.records()]
    out = []
    for shape, record in zip(shapes, records):
        rings = []
        for ring in rings_of(shape):
            simplified = flat(douglas_peucker(ring, tolerance), decimals)
            if len(simplified) >= smallest * 2:
                rings.append(simplified)
        if rings:
            out.append({"name": (record.get("name") or "").strip(), "nameAr": (record.get("name_ar") or "").strip(), "rank": int(record.get("scalerank") or 0), "rings": rings})
    return {
        "dataset": dataset,
        "source": "Natural Earth, lakes (naturalearthdata.com), public domain",
        "version": version_of(ne_dir / dataset / f"{dataset}.shp"),
        "simplified": {"method": "Douglas-Peucker", "tolerance_deg": tolerance, "decimals": decimals, "smallest_ring_points": smallest},
        "note": "rings are [lon, lat, ...] in WGS84 degrees, filled with the even-odd rule; rank is Natural Earth's SCALERANK, smaller is more prominent",
        "lakes": out,
    }


def rivers(ne_dir):
    dataset, tolerance, decimals, smallest = RIVER_LAYER
    reader = read(dataset, ne_dir)
    shapes = reader.shapes()
    records = [r.as_dict() for r in reader.records()]
    out = []
    for shape, record in zip(shapes, records):
        for ring in rings_of(shape):
            simplified = flat(douglas_peucker(ring, tolerance), decimals)
            if len(simplified) >= smallest * 2:
                out.append(
                    {
                        "name": (record.get("name_en") or record.get("name") or "").strip(),
                        "nameAr": (record.get("name_ar") or "").strip(),
                        "kind": (record.get("featurecla") or "").strip(),
                        "rank": int(record.get("scalerank") or 0),
                        "line": simplified,
                    }
                )
    return {
        "dataset": dataset,
        "source": "Natural Earth, rivers and lake centerlines (naturalearthdata.com), public domain",
        "version": version_of(ne_dir / dataset / f"{dataset}.shp"),
        "simplified": {"method": "Douglas-Peucker", "tolerance_deg": tolerance, "decimals": decimals, "smallest_line_points": smallest},
        "note": "each river is [lon, lat, ...] in WGS84 degrees; kind is River or Lake Centerline; rank is SCALERANK, smaller is a larger river and draws wider",
        "rivers": out,
    }


def place(record):
    dataset_name = (record.get("NAME") or "").strip()
    name = NAME_FIXES.get(dataset_name) or (record.get("NAME_EN") or dataset_name).strip()
    ascii_name = (record.get("NAMEASCII") or name).strip()
    arabic = NAME_AR_FIXES.get(dataset_name, (record.get("NAME_AR") or "").strip())
    return {
        "name": name,
        "ascii": ascii_name,
        "nameAr": arabic,
        "country": (record.get("ADM0NAME") or "").strip(),
        "lon": round(float(record.get("LONGITUDE") or 0.0), 4),
        "lat": round(float(record.get("LATITUDE") or 0.0), 4),
        "population": int(record.get("POP_MAX") or 0),
        "rank": int(record.get("SCALERANK") or 0),
        "capital": bool(record.get("ADM0CAP") or 0),
    }


def places(ne_dir):
    out = []
    for dataset in (PLACES_50M, PLACES_10M):
        reader = read(dataset, ne_dir)
        for record in reader.records():
            row = record.as_dict()
            if dataset == PLACES_10M and (row.get("ADM0NAME") or "").strip() != PLACES_EXTRA_COUNTRY:
                continue
            out.append(place(row))
    # the 10m set repeats the 50m cities; keep the first (50m) copy of each name and place
    seen = set()
    unique = []
    for row in out:
        key = (row["name"].lower(), round(row["lon"], 1), round(row["lat"], 1))
        if key in seen:
            continue
        seen.add(key)
        unique.append(row)
    unique.extend(MANUAL_PLACES)
    for row in unique:
        if row.get("ascii") == row["name"]:
            del row["ascii"]
    unique.sort(key=lambda p: (-p["population"], p["name"]))
    return {
        "dataset": f"{PLACES_50M} plus {PLACES_EXTRA_COUNTRY} from {PLACES_10M}",
        "source": "Natural Earth, populated places (naturalearthdata.com), public domain",
        "versions": {PLACES_50M: version_of(ne_dir / PLACES_50M / f"{PLACES_50M}.shp"), PLACES_10M: version_of(ne_dir / PLACES_10M / f"{PLACES_10M}.shp")},
        "fields": {
            "name": "English display name (Natural Earth NAME_EN)",
            "ascii": "ASCII spelling, for search",
            "nameAr": "Arabic name (Natural Earth NAME_AR, with our corrections for known errors)",
            "country": "country name, English",
            "lon": "longitude, WGS84",
            "lat": "latitude, WGS84",
            "population": "POP_MAX",
            "rank": "SCALERANK, smaller is more prominent",
            "capital": "ADM0CAP",
        },
        "note": "sorted by population, largest first; search matches name, ascii and nameAr",
        "places": unique,
    }


def main():
    ne_dir = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "/tmp/ne")
    out_dir = pathlib.Path(sys.argv[2] if len(sys.argv) > 2 else "/tmp/mapdata/out")
    out_dir.mkdir(parents=True, exist_ok=True)
    written = []

    def emit(name, doc, count, extra=""):
        path = out_dir / name
        path.write_text(json.dumps(doc, separators=(",", ":"), ensure_ascii=False) + "\n")
        written.append((name, path.stat().st_size, count, extra))

    for dataset, _kind, tolerance, decimals, smallest in LAND_LAYERS:
        doc = land(ne_dir, dataset, tolerance, decimals, smallest)
        emit(f"land_{dataset.split('_')[1]}.json", doc, sum(len(r) // 2 for r in doc["rings"]), f"{len(doc['rings'])} rings")
    doc = lakes(ne_dir)
    emit("lakes_50m.json", doc, sum(len(r) // 2 for l in doc["lakes"] for r in l["rings"]), f"{len(doc['lakes'])} lakes")
    doc = rivers(ne_dir)
    emit("rivers_50m.json", doc, sum(len(r["line"]) // 2 for r in doc["rivers"]), f"{len(doc['rivers'])} rivers")
    doc = places(ne_dir)
    emit("places_50m.json", doc, len(doc["places"]), f"{sum(1 for p in doc['places'] if p['nameAr'])} with Arabic")

    for name, size, count, extra in written:
        print(f"{name}: {size / 1024:.0f} KB, {count} points/rows, {extra}")


if __name__ == "__main__":
    main()
