# Cryo — Roadmap

## Next

- **Schema diagram** (like CryoDB): ER diagram of a database/schema rendered on a canvas.
  Tables as cards (columns, PK/FK badges, types), foreign keys as routed edges, pan/zoom,
  auto-layout, minimap, filter by schema, click-through to table structure, export PNG/SVG.
  Needs a canvas-based element (gpui `canvas` + custom paint for edges, virtualized cards).

## Known placeholders

- Real drivers, connection pooling and query execution.
- Real AI provider integration for Cryo AI.
- Windows/macOS packaging (signing, notarization, installers) and native CI builds.
