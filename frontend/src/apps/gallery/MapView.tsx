import "maplibre-gl/dist/maplibre-gl.css";
import maplibregl, { type GeoJSONSource, type Map as MLMap } from "maplibre-gl";
import { useEffect, useRef, useState } from "react";
import { Icon } from "../../components/icons";
import { EmptyState, Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { G, query, type Filters, type GallerySettings } from "./api";
import { attribution, gallerySettings, tileUrl } from "./InfoPanel";

interface Point { id: number; lat: number; lon: number; thumb: number | null; takenAt: number | null }

/** Clustered photo map. Loaded only when the map view is opened. */
/** Bounding box around coordinates, padded so single points are not zero-sized. */
function around(coords: [number, number][]) {
  const lats = coords.map((c) => c[1]);
  const lons = coords.map((c) => c[0]);
  const pad = 0.0008;
  return `${(Math.min(...lats) - pad).toFixed(5)},${(Math.min(...lons) - pad).toFixed(5)},${(Math.max(...lats) + pad).toFixed(5)},${(Math.max(...lons) + pad).toFixed(5)}`;
}

export default function MapView({ filters, onArea, onSettings }: {
  filters: Filters;
  onArea: (bbox: string) => void;
  onSettings: () => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const map = useRef<MLMap | null>(null);
  const [settings, setSettings] = useState<GallerySettings | null>(null);
  const [points, setPoints] = useState<Point[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => void gallerySettings().then(setSettings, (e: unknown) => setError(errorMessage(e))), []);
  useEffect(() => void api<Point[]>(`${G}/map${query({ ...filters, bbox: undefined })}`).then(setPoints, (e: unknown) => setError(errorMessage(e))), [filters]);

  const tiles = tileUrl(settings);

  useEffect(() => {
    if (!box.current || !tiles || !points) return;
    const m = new maplibregl.Map({
      container: box.current,
      style: {
        version: 8,
        sources: { base: { type: "raster", tiles: [tiles], tileSize: 256, attribution: attribution(settings), maxzoom: 19 } },
        layers: [{ id: "base", type: "raster", source: "base" }],
      },
      center: points[0] ? [points[0].lon, points[0].lat] : [0, 20],
      zoom: points.length ? 3 : 1.5,
      attributionControl: { compact: true },
    });
    map.current = m;
    m.addControl(new maplibregl.NavigationControl({ showCompass: false }), "top-right");
    m.on("load", () => {
      m.addSource("photos", {
        type: "geojson",
        cluster: true,
        clusterRadius: 48,
        clusterMaxZoom: 16,
        data: { type: "FeatureCollection", features: points.map((p) => ({ type: "Feature", geometry: { type: "Point", coordinates: [p.lon, p.lat] }, properties: { id: p.id } })) },
      });
      m.addLayer({ id: "clusters", type: "circle", source: "photos", filter: ["has", "point_count"], paint: { "circle-color": "#171716", "circle-radius": ["step", ["get", "point_count"], 16, 25, 21, 250, 27], "circle-stroke-width": 3, "circle-stroke-color": "#ffffff" } });
      m.addLayer({ id: "count", type: "symbol", source: "photos", filter: ["has", "point_count"], layout: { "text-field": ["get", "point_count_abbreviated"], "text-size": 12 }, paint: { "text-color": "#ffffff" } });
      m.addLayer({ id: "single", type: "circle", source: "photos", filter: ["!", ["has", "point_count"]], paint: { "circle-color": "#8E3B4A", "circle-radius": 7, "circle-stroke-width": 2.5, "circle-stroke-color": "#ffffff" } });
      if (points.length > 1) {
        const b = new maplibregl.LngLatBounds();
        for (const p of points) b.extend([p.lon, p.lat]);
        m.fitBounds(b, { padding: 60, maxZoom: 13, duration: 0 });
      }
    });
    m.on("click", "clusters", async (e) => {
      const f = e.features?.[0];
      if (!f) return;
      const src = m.getSource("photos") as GeoJSONSource;
      const leaves = await src.getClusterLeaves(f.properties.cluster_id as number, 500, 0);
      const zoom = await src.getClusterExpansionZoom(f.properties.cluster_id as number);
      if (zoom <= 16 && m.getZoom() < zoom) m.easeTo({ center: (f.geometry as unknown as { coordinates: [number, number] }).coordinates, zoom });
      else onArea(around(leaves.map((l) => (l.geometry as unknown as { coordinates: [number, number] }).coordinates)));
    });
    m.on("click", "single", (e) => {
      const g = e.features?.[0]?.geometry as unknown as { coordinates: [number, number] } | undefined;
      if (g) onArea(around([g.coordinates]));
    });
    for (const layer of ["clusters", "single"]) {
      m.on("mouseenter", layer, () => { m.getCanvas().style.cursor = "pointer"; });
      m.on("mouseleave", layer, () => { m.getCanvas().style.cursor = ""; });
    }
    return () => {
      m.remove();
      map.current = null;
    };
  }, [tiles, points, settings, onArea]);

  if (error) return <Notice tone="error">{error}</Notice>;
  if (settings && !tiles) {
    return (
      <EmptyState icon="map" title="The map is off" action={<button type="button" className="btn btn-primary" onClick={onSettings}>Choose a map</button>}>
        Feather does not contact any map service until you choose one. Your photo locations stay on this server either way; place names still work offline.
      </EmptyState>
    );
  }
  return (
    <div className="relative">
      <div ref={box} className="h-[calc(100vh-220px)] min-h-[420px] overflow-hidden rounded-[28px] bg-[var(--surface-3)]" />
      {points && points.length === 0 && <p className="absolute top-4 left-1/2 -translate-x-1/2 rounded-full bg-ink px-4 py-2 text-sm text-white">No photos with a location yet</p>}
      {points && points.length > 0 && (
        <button type="button" className="btn btn-primary absolute bottom-5 left-1/2 -translate-x-1/2 shadow-lg" onClick={() => {
          const b = map.current?.getBounds();
          if (b) onArea(`${b.getSouth().toFixed(5)},${b.getWest().toFixed(5)},${b.getNorth().toFixed(5)},${b.getEast().toFixed(5)}`);
        }}><Icon name="grid" size={16} /> Show photos in this area</button>
      )}
      <p className="sr-only" aria-live="polite">{points?.length ?? 0} photos with a location</p>
    </div>
  );
}
