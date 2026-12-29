# Video model capability registry

The checked-in [video-models.yaml](../crates/leeway-providers/src/media/video-models.yaml) is the
reviewed inventory of exact model/protocol mappings. Add a model using an existing adapter only after
checking its official API schema. Keep the source URL and verification date, and use explicit
`null` for an unverified numeric limit. A new provider protocol or incompatible input schema
requires Rust adapter work; YAML cannot create a request encoder or prove continuity quality.

The packaged app bundles this reviewed inventory. To update a running installation without
rebuilding/restarting, copy that complete YAML file to `$LEEWAY_HOME/video-models.yaml`
(default `~/.leeway/video-models.yaml`). Edit a temporary copy, then atomically replace the file.
The next capability lookup or relevant video request reads and validates the file. Keep the
bundled entries and their adapter identities; update documented limits/evidence or add new exact
IDs with compatible adapters. Remove the local file to return to bundled defaults.

Invalid schema versions, unknown fields/protocols/adapters, duplicate IDs, incompatible mappings,
missing bundled mappings, inconsistent limits, invalid evidence dates, and unreadable or oversized
files cause explicit registry errors. Video requests needing that registry are not dispatched on
invalid data; each generation uses one snapshot even if the file changes during the request.

This is local user-managed configuration, not automatic provider discovery, remote downloads,
or a benchmark of output quality. Submit reviewed changes to the checked-in inventory to share
them with future distributions. No provider calls are needed to inspect the registry.
