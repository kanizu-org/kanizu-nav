/**
 * Runtime Zod validation for `.knznav` manifest & walking graph payloads.
 * Mirrors `schemas/manifest.v1.schema.json` and `schemas/graph.v1.schema.json`,
 * supporting v1.0 and the additive v1.1 and v1.2 fields while surfacing clear errors on
 * malformed archives.
 */
import { z } from 'zod';

const SCHEMA_VERSION_RE = /^1\.(0|[1-9][0-9]*)$/;
const SHA256_RE = /^sha256:[0-9a-f]{64}$/;
const CATALOG_VERSION_RE = /^[a-z0-9-]+-v[0-9]+$/;

const l10nPartial = z.object({
  ja: z.string().optional(),
  en: z.string().optional(),
});

const l10nRequiredJa = z.object({
  ja: z.string(),
  en: z.string().optional(),
});

const floorSchema = z.object({
  level_id: z.string().min(1),
  ordinal: z.number().int(),
  short_name: z.string().min(1),
  name: l10nPartial.optional(),
  z_m: z.number().finite(),
  display_order: z.number().int().optional(),
  external_codes: z.record(z.string(), z.array(z.string())).optional(),
  glb_path: z.string().min(1),
  bbox_wgs84: z.tuple([z.number(), z.number(), z.number(), z.number()]).optional(),
});

const portalSchema = z.object({
  id: z.string().min(1),
  level_id: z.string().min(1),
  lon: z.number().min(-180).max(180),
  lat: z.number().min(-90).max(90),
  z_m: z.number().finite(),
  target_station_id: z.string().min(1).optional(),
  name: z.union([z.string(), l10nPartial]).optional(),
});

export const manifestV1Schema = z
  .object({
    schema_version: z.string().regex(SCHEMA_VERSION_RE, 'must be 1.x (e.g. "1.0" or "1.1")'),
    station_id: z.string().min(1),
    name: l10nRequiredJa,
    generated_at: z.string().min(1).optional(),
    generator: z
      .object({
        tool: z.literal('kanizu'),
        version: z.string().optional(),
      })
      .optional(),
    content_hash: z.string().regex(SHA256_RE, 'must be "sha256:<64 hex chars>"').optional(),
    frame: z.enum(['station-local-tp', 'ecef-enu']).optional(),
    vertical_datum: z.string().min(1).optional(),
    anchor: z.object({
      lon: z.number().min(-180).max(180),
      lat: z.number().min(-90).max(90),
      elev_m: z.number().finite(),
    }),
    floors: z.array(floorSchema).min(1, 'at least one floor is required'),
    entries: z.object({
      imdf_manifest: z.string().optional(),
      pmtiles_2d: z.string().optional(),
      tileset_3d: z.string().optional(),
      circulation_glb: z.string().optional(),
      // v1.2 additive entries: parametric circulation, its irregular-polygon fallback
      // mesh, and instanced props drawn from an app-bundled catalog.
      circulation_spec: z.string().min(1).optional(),
      circulation_fallback_glb: z.string().min(1).optional(),
      prop_instances: z.string().min(1).optional(),
      context_glb: z.string().optional(),
      network_graph: z.string().min(1),
      poi_index: z.string().min(1),
      icon_atlas: z.string().optional(),
    }),
    budget_report: z
      .object({
        total_bytes: z.number().int().nonnegative().optional(),
        bytes_3d: z.number().int().nonnegative().optional(),
        bytes_imdf: z.number().int().nonnegative().optional(),
        bytes_network: z.number().int().nonnegative().optional(),
        max_object_triangles: z.number().int().nonnegative().optional(),
        total_triangles: z.number().int().nonnegative().optional(),
      })
      .optional(),
    asset_catalog_version: z.string().regex(CATALOG_VERSION_RE, 'must match ^[a-z0-9-]+-v[0-9]+$').optional(),
    mesh_encoding: z
      .object({
        quantized: z.boolean().optional(),
        meshopt_compression: z.boolean().optional(),
        index_16bit_chunks: z.boolean().optional(),
        vertex_stride_bytes: z.number().int().min(4).multipleOf(4).optional(),
      })
      .optional(),
    checksums: z.record(z.string(), z.string().regex(SHA256_RE)).optional(),
    portals: z.array(portalSchema).optional(),
    credits: z.array(z.string()).optional(),
  })
  .superRefine((m, ctx) => {
    if (/^1\.[1-9][0-9]*$/.test(m.schema_version) && !m.content_hash) {
      ctx.addIssue({
        code: 'custom',
        path: ['content_hash'],
        message: 'content_hash is required for schema_version 1.1+',
      });
    }
    if (m.entries.prop_instances && !m.asset_catalog_version) {
      ctx.addIssue({
        code: 'custom',
        path: ['asset_catalog_version'],
        message: 'asset_catalog_version is required when entries.prop_instances is present',
      });
    }
  });

export type ManifestV1 = z.infer<typeof manifestV1Schema>;

const doorSide = z.enum(['front', 'rear', 'left', 'right']);

const graphNodeSchema = z.object({
  id: z.number().int().nonnegative(),
  lon: z.number().min(-180).max(180),
  lat: z.number().min(-90).max(90),
  level_id: z.string().min(1),
  z_m: z.number().finite(),
  unit_id: z.string().optional(),
  kind: z.enum(['walk', 'landing', 'gate', 'elevator', 'entrance', 'platform']).optional(),
});

const graphEdgeSchema = z.object({
  id: z.number().int().nonnegative(),
  from: z.number().int().nonnegative(),
  to: z.number().int().nonnegative(),
  cost_m: z.number().nonnegative(),
  step_free: z.boolean(),
  one_way: z.boolean(),
  fare_gate: z.boolean().optional(),
  paid_zone: z.boolean().optional(),
  connector: z.enum(['stairs', 'escalator', 'elevator', 'ramp', 'moving_walkway']).nullable().optional(),
  unit_id: z.string().optional(),
  stair_assembly_id: z.string().optional(),
  // v1.1 additive fields
  asset_id: z.string().optional(),
  key: z.string().optional(),
  reversible: z.boolean().optional(),
  fare_zone_id: z.string().nullable().optional(),
  indoor: z.boolean().optional(),
  width_m: z.number().nonnegative().optional(),
  door_hint: z
    .object({
      entry: doorSide.optional(),
      exit: doorSide.optional(),
    })
    .optional(),
  via: z.array(z.tuple([z.number().finite(), z.number().finite(), z.number().finite()])).optional(),
  // optional presentation hints used by synthetic / preview packages
  outdoor: z.boolean().optional(),
  connector_id: z.string().optional(),
  name: z.union([z.string(), l10nPartial]).optional(),
  ic_only: z.boolean().optional(),
});

export const graphV1Schema = z.object({
  schema_version: z.string().regex(SCHEMA_VERSION_RE, 'must be 1.x (e.g. "1.0" or "1.1")'),
  nodes: z.array(graphNodeSchema),
  edges: z.array(graphEdgeSchema),
});

export type GraphV1 = z.infer<typeof graphV1Schema>;

/** Turn a ZodError into a short, readable error message with the offending field path. */
export function formatValidationError(fileLabel: string, err: z.ZodError): string {
  const first = err.issues.slice(0, 2).map((issue) => {
    const path = issue.path.length ? issue.path.join('.') : '(root)';
    return `${path}: ${issue.message}`;
  });
  const extra = err.issues.length > 2 ? ` (+${err.issues.length - 2} more)` : '';
  return `${fileLabel} invalid (${first.join('; ')}${extra})`;
}
