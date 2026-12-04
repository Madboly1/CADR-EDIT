"""Build the map data Kadr bundles, from Natural Earth shapefiles.

Natural Earth (https://www.naturalearthdata.com/) is public domain: no attribution is
required, and commercial use and modification are allowed. This script is the record of how
`assets/map/*.json` was produced, so the same inputs reproduce the same files byte for byte.

Usage:
    python3 build_map_data.py NE_DIR OUT_DIR

NE_DIR holds the unzipped Natural Earth directories:
    ne_50m_land/ne_50m_land.shp
    ne_110m_land/ne_110m_land.shp
    ne_50m_populated_places/ne_50m_populated_places.shp
Download them from https://naciscdn.org/naturalearth/{50m,110m}/{physical,cultural}/<name>.zip
and keep each <name>.VERSION.txt beside the .shp: its contents are written into the JSON.

Requires pyshp (`python3 -m pip install pyshp`).
"""

import json
import math
import pathlib
import sys

import shapefile

# layer, shape kind, Douglas-Peucker tolerance in degrees, coordinate decimals, smallest kept ring
LAYERS = [
    ("ne_50m_land", "poly", 0.08, 2, 4),
    ("ne_110m_land", "poly", 0.0, 2, 3),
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


def land(ne_dir, dataset, tolerance, decimals, smallest):
    reader = shapefile.Reader(str(ne_dir / dataset / f"{dataset}.shp"))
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


def places(ne_dir, dataset):
    reader = shapefile.Reader(str(ne_dir / dataset / f"{dataset}.shp"))
    fields = [f[0] for f in reader.fields[1:]]
    out = []
    for record in reader.records():
        row = record.as_dict()
        name = (row.get("NAME") or "").strip()
        if not name:
            continue
        out.append(
            {
                "name": name,
                "ascii": (row.get("NAMEASCII") or name).strip(),
                "country": (row.get("ADM0NAME") or "").strip(),
                "lon": round(float(row.get("LONGITUDE") or 0.0), 4),
                "lat": round(float(row.get("LATITUDE") or 0.0), 4),
                "population": int(row.get("POP_MAX") or 0),
                "rank": int(row.get("SCALERANK") or 0),
                "capital": bool(row.get("ADM0CAP") or 0),
            }
        )
    out.sort(key=lambda p: (-p["population"], p["name"]))
    return {
        "dataset": dataset,
        "source": "Natural Earth, populated places (naturalearthdata.com), public domain",
        "version": version_of(ne_dir / dataset / f"{dataset}.shp"),
        "fields": {k: v for k, v in {"name": "display name", "ascii": "ASCII name for search", "country": "country name", "lon": "longitude, WGS84", "lat": "latitude, WGS84", "population": "POP_MAX", "rank": "SCALERANK, smaller is more prominent", "capital": "ADM0CAP"}.items()},
        "note": "sorted by population, largest first; rank is Natural Earth's SCALERANK",
        "places": out,
    }


def main():
    ne_dir = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "/tmp/ne")
    out_dir = pathlib.Path(sys.argv[2] if len(sys.argv) > 2 else "/tmp/mapdata/out")
    out_dir.mkdir(parents=True, exist_ok=True)
    written = []
    for dataset, _kind, tolerance, decimals, smallest in LAYERS:
        doc = land(ne_dir, dataset, tolerance, decimals, smallest)
        name = f"land_{dataset.split('_')[1]}.json"
        path = out_dir / name
        path.write_text(json.dumps(doc, separators=(",", ":"), ensure_ascii=False) + "\n")
        written.append((name, path.stat().st_size, sum(len(r) // 2 for r in doc["rings"]), len(doc["rings"])))
    doc = places(ne_dir, "ne_50m_populated_places")
    path = out_dir / "places_50m.json"
    path.write_text(json.dumps(doc, separators=(",", ":"), ensure_ascii=False) + "\n")
    written.append(("places_50m.json", path.stat().st_size, len(doc["places"]), 0))
    for name, size, a, b in written:
        print(f"{name}: {size / 1024:.0f} KB, {a} points/places, {b} rings")


if __name__ == "__main__":
    main()
