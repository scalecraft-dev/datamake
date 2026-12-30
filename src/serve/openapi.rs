use crate::config::{Definition, Export};
use serde_json::{json, Map, Value};

/// Generate an OpenAPI 3.1 document from the shared visibility-filtered
/// route list (`context::discoverable_routes` — ADR 0012 §4: one list, never
/// an independent re-application of the predicate). The interface is the
/// single source of truth, so the spec is derived, never hand-annotated.
/// `version` is the context document's interface digest (ADR 0012 §7) — it
/// moves when the interface moves, not when data refreshes under it.
/// `description` is the cell's declared one-liner (ADR 0012 §3) when the
/// author wrote one.
///
/// Meta path items (`/`, `/context`, `/openapi.json`) are **always**
/// emitted, `routes` or not — the honesty fix ADR 0013 §8 makes in the same
/// change: before this, the spec described only data paths, so `/context`
/// and `/openapi.json` appeared nowhere and `--no-data` served `"paths": {}`
/// while three routes were live. Data path items stay gated on `routes`
/// (empty under `--no-data`, since those affordances genuinely don't exist
/// there).
#[cfg_attr(not(test), allow(dead_code))]
pub fn generate(
    cell: &str,
    description: Option<&str>,
    routes: &[(String, Export)],
    version: &str,
    base_path: &str,
) -> Value {
    generate_with_all(
        cell,
        description,
        routes,
        routes,
        &[],
        &[],
        &[],
        version,
        base_path,
    )
}

/// `generate`, with the data routes (`routes`, what is mounted) and the
/// discoverable routes (`all_routes`, every export `/context/{route}` can
/// name — bound ones included) given separately. `definitions` is the
/// cell's glossary (ADR 0017 §6) — `terms`'s documented `enum` is
/// generated from it, term then alias, in declared order, with every
/// addressable Ossie dataset/field/metric name or synonym appended
/// (`semantic_lookup`, ADR 0018 §7). `semantic_models` names `/context`'s
/// `model` parameter's enum — the same index the document's own
/// `semantic_models[]` carries.
#[allow(clippy::too_many_arguments)]
pub fn generate_with_all(
    cell: &str,
    description: Option<&str>,
    routes: &[(String, Export)],
    all_routes: &[(String, Export)],
    definitions: &[Definition],
    semantic_models: &[crate::context::SemanticModelIndexDoc],
    semantic_lookup: &[crate::context::SemanticLookupEntry],
    version: &str,
    base_path: &str,
) -> Value {
    let terms_vocabulary = terms_vocabulary(definitions, semantic_lookup);
    // M6: a model name outside `?model=`'s grammar ([A-Za-z0-9_.-]{1,128},
    // no spaces — stricter than `terms`) still lists in the document's
    // `semantic_models[]`, but must not enter this enum — it would 400 at
    // the door the moment a caller tried the value the enum itself offered.
    let model_vocabulary: Vec<Value> = semantic_models
        .iter()
        .filter(|m| crate::context::is_model_token(&m.name))
        .map(|m| json!(m.name))
        .collect();
    let mut paths = Map::new();
    paths.insert("/".to_string(), health_path_item());
    paths.insert(
        "/context".to_string(),
        context_path_item(&terms_vocabulary, &model_vocabulary),
    );
    paths.insert(
        "/context/{route}".to_string(),
        context_export_path_item(all_routes, &terms_vocabulary),
    );
    paths.insert("/openapi.json".to_string(), openapi_path_item());
    for (route, export) in routes {
        paths.insert(format!("/{route}"), path_item(export));
    }
    let mut doc = json!({
        "openapi": "3.1.0",
        "info": {
            "title": cell,
            "version": version,
            "description": description.unwrap_or("Generated from the cell interface")
        },
        "paths": Value::Object(paths)
    });
    // A mounted cell (ADR 0014) declares its base in `servers`, never by
    // rewriting path keys: those are derived from route keys, which are
    // contract (`name@major`), and prefixing them would fold the deployment's
    // mount point into a contract-derived identifier.
    if !base_path.is_empty() {
        doc["servers"] = json!([{ "url": base_path }]);
    }
    doc
}

fn health_path_item() -> Value {
    json!({
        "get": {
            "summary": "Liveness",
            "description": "Pre-auth liveness: cell name, status, and (published mode) the \
                            served execution number.",
            "responses": {
                "200": { "description": "cell + status; execution present in published mode" }
            }
        }
    })
}

/// Term then alias, declared order (ADR 0017 §6) — the `route` parameter's
/// enumeration precedent, generated from the same list the handler
/// (`serve::resolve_terms`) matches against, so a change to the glossary is
/// a compile-visible change here too.
fn terms_vocabulary(
    definitions: &[Definition],
    semantic_lookup: &[crate::context::SemanticLookupEntry],
) -> Vec<Value> {
    let mut v = Vec::new();
    for d in definitions {
        v.push(json!(d.term));
        for a in &d.aliases {
            v.push(json!(a));
        }
    }
    // ADR 0018 §7: every addressable Ossie dataset/field/metric name or
    // synonym joins the same lookup index — `resolve_terms`'s Ossie half
    // matches against the identical list.
    for e in semantic_lookup {
        v.push(json!(e.token));
    }
    v
}

/// `/context`'s `include`, `terms`, `model`, and `view` parameters,
/// documented from `INCLUDE_SECTIONS`/`VIEW_SECTIONS` (`serve::
/// INCLUDE_SECTIONS`/`serve::VIEW_SECTIONS`), the cell's glossary plus
/// Ossie lookup, and the bound semantic model index respectively — the
/// exact vocabularies `validate_context_query`/`resolve_terms`/
/// `resolve_model` enforce, so none can drift from what's generated here
/// (ADR 0013 §8, ADR 0017 §6, ADR 0018 §7, item 2).
fn context_path_item(terms_vocabulary: &[Value], model_vocabulary: &[Value]) -> Value {
    let sections: Vec<Value> = super::INCLUDE_SECTIONS.iter().map(|s| json!(s)).collect();
    let views: Vec<Value> = super::VIEW_SECTIONS.iter().map(|s| json!(s)).collect();
    json!({
        "get": {
            "summary": "The cell's context document (ADR 0012)",
            "description": "The interface made machine-readable: declared schema/grain/meaning, \
                            the query grammar, and (once built) provenance and measurements.",
            "parameters": [
                {
                    "name": "include",
                    "in": "query",
                    "required": false,
                    "style": "form",
                    "explode": false,
                    "description": "Comma-separated optional sections to inline. Omit for the \
                                    default document; `docs` inlines every declared docs page; \
                                    `check` inlines the per-column census on every bound \
                                    export's `check`. Each section named in the response's \
                                    `included` array is inlined ON THE RECORDS it belongs to — \
                                    `include=docs` echoes `\"included\": [\"docs\"]` and sets \
                                    `content` on each `docs[]` entry; `include=check` echoes \
                                    `\"included\": [\"check\"]` and sets `columns` on each \
                                    `exports[].check`. `included` holds section names, never \
                                    the content itself.",
                    "schema": { "type": "array", "items": { "type": "string", "enum": sections } }
                },
                {
                    "name": "terms",
                    "in": "query",
                    "required": false,
                    "style": "form",
                    "explode": false,
                    "description": "Comma-separated term/alias list (ADR 0017) that narrows \
                                    `definitions[]` and, under `include=docs`, `docs[]` to \
                                    those terms' `definition:<term>` pages only. A token may \
                                    contain spaces — ask for a multi-word term in its own \
                                    words (`white paper`). Matching is case-insensitive and \
                                    treats space, `_` and `-` as one separator; an unmatched \
                                    token is echoed in `missing_terms`, never a 400 or 404. On \
                                    this door (never \
                                    `/context/{route}`), also projects `exports[]` to the \
                                    index shape (item 3) — the same projection `?view=index` \
                                    applies — since asking for a handful of terms has no reason \
                                    to pay for every export's full body too.",
                    "schema": { "type": "array", "items": { "type": "string",
                                                              "enum": terms_vocabulary } }
                },
                {
                    "name": "model",
                    "in": "query",
                    "required": false,
                    "description": "One Apache Ossie semantic model name (ADR 0018 §7) — \
                                    returns that model in full as `semantic_model`, composable \
                                    with `terms`. A whole-cell view: not accepted on \
                                    `/context/{route}` (400). Also projects `exports[]` to the \
                                    index shape (item 3), same reason as `terms`.",
                    "schema": { "type": "string", "enum": model_vocabulary }
                },
                {
                    "name": "view",
                    "in": "query",
                    "required": false,
                    "description": "`full` (default) or `index` (item 2). `index` projects \
                                    every `exports[]` entry to identity, claims, and \
                                    affordances (`ExportDoc::to_index`) — no `schema`, `check`, \
                                    `probe`, or `semantic[]` bodies; declared column names ride \
                                    `columns[]` and bound Ossie datasets ride \
                                    `semantic_datasets[]` instead. Composes with `include`, \
                                    `terms`, and `model`. Not accepted on `/context/{route}` \
                                    (400) — a single-export door is already the index's whole \
                                    point.",
                    "schema": { "type": "string", "enum": views }
                }
            ],
            "responses": {
                "200": {
                    "description": "the context document",
                    "content": { "application/json": { "schema": context_schema() } }
                },
                "304": { "description": "not modified (If-None-Match matched the current ETag \
                                          for the requested variant)" },
                "400": { "description": "unknown query parameter; an unrecognized/empty \
                                          `include` section; a `terms`/`model` token that's \
                                          empty, out of grammar, or (terms) exceeds the token \
                                          cap; or an unrecognized `view`" },
                "401": { "description": "missing or unknown bearer token (cell has access.roles)" },
                "403": { "description": "cell is not shareable, or the token's roles do not \
                                          include an allowed role" },
                "404": { "description": "unknown `model=` — the response names the models \
                                          that exist" }
            }
        }
    })
}

/// The context document's response shape (ADR 0015: flat, per-field
/// provenance). Hand-written against `context::ContextDocument` and pinned
/// to it by `context_schema_names_every_top_level_document_key` — the
/// `/context` 200 used to be a bare description string, so nothing in the
/// spec said where `include=` content lands or that `binding` exists.
fn context_schema() -> Value {
    json!({
        "type": "object",
        "required": ["datamk_context", "cell", "status", "grain_verified", "exports",
                     "upstreams", "definitions", "missing_terms", "definitions_request", "docs",
                     "include_request", "index_request", "data", "notes", "included"],
        "description": "One level, no regions. A fact is a CLAIM iff its record carries \
                        `from` (who said it); a fact is a MEASUREMENT iff it sits in a \
                        block with a timestamp (`build`, `source_check`, `freshness`, an \
                        export's `probe`/`check`). Absent facts are omitted, never \
                        fabricated.",
        "properties": {
            "datamk_context": {
                "type": "integer",
                "const": crate::context::DATAMK_CONTEXT_VERSION,
                "description": "Document-schema version."
            },
            "cell": { "type": "string" },
            "status": {
                "type": "string",
                "enum": ["draft", "verified_at_source", "verified"],
                "description": "Weakest to strongest. `verified` means a published, \
                                verify-gated execution stands behind this document."
            },
            "grain_verified": { "type": "boolean" },
            "description": { "type": "string" },
            "from": from_schema("description"),
            "discovered_from": {
                "type": "object",
                "description": "Present iff the interface was discovered from a modeling \
                                tool's deployed state (ADR 0016): which tool, environment, \
                                plan, and how \"deployed\" is evidenced.",
                "properties": {
                    "tool": { "type": "string" },
                    "environment": { "type": "string" },
                    "plan_id": { "type": "string" },
                    "finalized_at": { "type": "string", "format": "date-time" },
                    "synced_at": { "type": "string", "format": "date-time" },
                    "evidence": { "type": "string", "enum": ["environment_row", "artifact_only"] }
                }
            },
            "exports": { "type": "array", "items": export_schema() },
            "upstreams": { "type": "array", "items": { "type": "object",
                "required": ["ref"],
                "properties": {
                    "ref": { "type": "string" },
                    "version": { "type": "integer", "description": "The author's pin." },
                    "execution": { "type": "integer",
                        "description": "What the Builder actually attached — a measurement." },
                    "data_as_of": { "type": "string", "format": "date-time" }
                }}},
            "definitions": { "type": "array",
                "description": "The glossary index (ADR 0017) — always present, never gated \
                                behind `include=`. Narrowed by `?terms=` and by \
                                `/context/{route}`.",
                "items": { "type": "object",
                "required": ["term", "description", "from"],
                "properties": {
                    "term": { "type": "string" },
                    "aliases": { "type": "array", "items": { "type": "string" } },
                    "description": { "type": "string" },
                    "applies_to": { "type": "array", "items": { "type": "string" },
                        "description": "`name@major` or `name@major.column`; empty means \
                                        cell-wide." },
                    "from": from_schema("description")
                }}},
            "missing_terms": { "type": "array", "items": { "type": "string" },
                "description": "`?terms=` tokens that resolved to no term or alias, echoed \
                                verbatim. An unknown term is not an error — 200 with the hits, \
                                this array names the misses." },
            "definitions_request": { "type": "string" },
            "docs": { "type": "array", "items": { "type": "object",
                "required": ["target", "source_path", "media_type"],
                "properties": {
                    "target": { "type": "string",
                                "description": "`cell`, an export's route key, or \
                                                `definition:<term>` (ADR 0017)." },
                    "source_path": { "type": "string",
                        "description": "The author's cell.yaml-relative file path. \
                                        NOT a URL and not fetchable — there is no \
                                        /docs route; use ?include=docs for content." },
                    "media_type": { "type": "string" },
                    "sha256": { "type": "string",
                                "description": "Release-time fingerprint; absent until released." },
                    "bytes": { "type": "integer" },
                    "content": { "type": "string",
                        "description": "Present only when `included` contains `docs`." }
                }}},
            "include_request": { "type": "string" },
            "index_request": { "type": "string",
                "description": "The affordance to fetch the index projection (item 2) — \
                                `context?view=index`, relative to the document's own URL." },
            "semantic_models": { "type": "array",
                "description": "Apache Ossie semantic-model index (ADR 0018 §7) — always \
                                present, `[]` without a bound `semantic_model:`. Full detail \
                                is `?model=`'s `semantic_model`, or per-route in \
                                `exports[].semantic`.",
                "items": { "type": "object",
                    "required": ["name", "file", "datasets", "bound", "metrics"],
                    "properties": {
                        "name": { "type": "string" },
                        "description": { "type": "string" },
                        "file": { "type": "string" },
                        "datasets": { "type": "integer" },
                        "bound": { "type": "integer" },
                        "metrics": { "type": "integer" }
                    }}},
            "semantic": { "type": "object",
                "description": "The bound semantic model's own provenance — a measurement, \
                                outside every digest. Present iff `semantic_model:` is \
                                declared and fresh; `checked_at` additionally requires a \
                                fresh `datamk verify` record.",
                "properties": {
                    "synced_at": { "type": "string", "format": "date-time" },
                    "content_sha256": { "type": "string" },
                    "resolved": { "type": "object",
                        "description": "`{\"dir\": true}` or `{\"commit\": \"...\"}` — never \
                                        the sync host's absolute directory path, which stays \
                                        in the sidecar only." },
                    "files": { "type": "integer" },
                    "checked_at": { "type": "string", "format": "date-time" }
                }},
            "semantic_model": { "type": "object",
                "description": "One Apache Ossie semantic model in full — `?model=` only. \
                                `datasets[]` includes unbound datasets (`routes: []`).",
                "required": ["name", "file", "datasets"],
                "properties": {
                    "name": { "type": "string" },
                    "description": { "type": "string" },
                    "ai_context": {},
                    "custom_extensions": semantic_extensions_schema(),
                    "file": { "type": "string" },
                    "datasets": { "type": "array", "items": semantic_dataset_schema() },
                    "relationships": { "type": "array", "items": semantic_relationship_schema() },
                    "metrics": { "type": "array", "items": semantic_metric_schema() }
                }},
            "semantic_matches": { "type": "array",
                "description": "`?terms=` hits against an Ossie model, dataset, field, metric, \
                                or synonym (ADR 0018 §7) — always present. Every hit is \
                                returned; a token colliding across two models lists both.",
                "items": { "type": "object",
                    "required": ["token", "kind", "model"],
                    "properties": {
                        "token": { "type": "string" },
                        "kind": { "type": "string",
                            "enum": ["model", "dataset", "field", "metric", "synonym"] },
                        "model": { "type": "string" },
                        "dataset": { "type": "string" },
                        "field": { "type": "string" },
                        "description": { "type": "string" },
                        "custom_extensions": semantic_extensions_schema()
                    }}},
            "build": {
                "type": "object",
                "description": "Provenance of the published execution behind this document. \
                                Absent when none stands behind it.",
                "properties": {
                    "execution": { "type": "integer" },
                    "snapshot_id": { "type": ["integer", "null"] },
                    "verify_outcome": { "type": "string" },
                    "started_at": { "type": "string", "format": "date-time" },
                    "finished_at": { "type": "string", "format": "date-time" },
                    "datamk_version": { "type": "string" },
                    "data_as_of": { "type": "string" }
                }
            },
            "source_check": {
                "type": "object",
                "description": "A live check of the bound exports against their declared \
                                sources. Per-export measurements ride `exports[].check`.",
                "properties": {
                    "outcome": { "type": "string" },
                    "checked_at": { "type": "string", "format": "date-time" },
                    "data_as_of": { "type": "string", "format": "date-time" },
                    "datamk_version": { "type": "string" }
                }
            },
            "freshness": { "type": "object",
                "description": "Server poll telemetry (hosted, published mode only): the \
                                execution being served, the newest seen, and the age of the \
                                last successful poll. Not data age (see `build.data_as_of`), \
                                and unrelated to each export's declared `freshness`." },
            "data": {
                "type": "object",
                "required": ["served_here", "channels"],
                "properties": {
                    "served_here": { "type": "boolean",
                        "description": "False when this endpoint serves no rows — see each \
                                        export's `binding` for where they are." },
                    "channels": { "type": "array", "items": { "type": "string" },
                        "description": "Operator hints from the profile. Free-form prose; \
                                        `exports[].binding` is the machine-readable target." }
                }
            },
            "notes": { "type": "array", "items": { "type": "string" } },
            "included": {
                "type": "array",
                "items": { "type": "string", "enum": super::INCLUDE_SECTIONS.iter()
                                                        .map(|s| json!(s))
                                                        .collect::<Vec<Value>>() },
                "description": "Section NAMES inlined by this response, never their content. \
                                `docs` means each `docs[]` entry carries `content`."
            }
        }
    })
}

/// The `from` map (ADR 0015 §2): field name -> origin, for every field of
/// the record that can originate in more than one place.
fn from_schema(fields: &str) -> Value {
    json!({
        "type": "object",
        "description": format!("Origin of each claim on this record ({fields}). Closed set."),
        "additionalProperties": { "type": "string", "enum": ["cell.yaml", "warehouse", "sqlmesh", "ossie"] }
    })
}

fn export_schema() -> Value {
    json!({
        "type": "object",
        "required": ["name", "version", "route", "contract", "grain", "schema"],
        "properties": {
            "name": { "type": "string" },
            "version": { "type": "string", "description": "Semver. The route keys on MAJOR." },
            "route": { "type": "string",
                "description": "The route key (`name@major`) — this export's identity and its \
                                docs `target`. It is also the HTTP path only when `query` is \
                                non-null; a bound export has no path." },
            "contract": { "type": "string", "enum": ["experimental", "supported"] },
            "description": { "type": "string" },
            "freshness": { "type": "string",
                "description": "The author's intended cadence (`daily`, `annual`, …), verbatim \
                                from cell.yaml. Advisory and unverified: nothing checks it \
                                against build or data age, and nothing in this document \
                                contradicts it when the data is stale. Read `build.data_as_of` \
                                and `build.finished_at` for what is measured, and \
                                `freshness_observed` where a discovered export has one." },
            "freshness_observed": {
                "type": "object",
                "description": "The measurement beside `freshness`, discovered exports only: \
                                the age of `deployed.intervals.end` (as the last sync recorded \
                                it) at `check.at`. Present iff `freshness` is declared, the \
                                tool reported an interval, and a live check stands. Never \
                                compared against the claim.",
                "required": ["at", "intervals_end", "age_seconds"],
                "properties": {
                    "at": { "type": "string", "format": "date-time" },
                    "intervals_end": { "type": "string", "format": "date-time" },
                    "age_seconds": { "type": "integer" }
                }
            },
            "grain": { "type": "array", "items": { "type": "string" } },
            "from": from_schema("description, grain"),
            "schema": { "type": "object", "additionalProperties": { "type": "object",
                "properties": {
                    "type": { "type": "string" },
                    "unit": { "type": "string" },
                    "description": { "type": "string" },
                    "from": from_schema("type, unit, description")
                }}},
            "query": {
                "type": ["object", "null"],
                "description": "The served query grammar. Null iff this export is bound — the \
                                machine-checkable signal that `GET /{route}` does not exist."
            },
            "binding": {
                "type": "object",
                "description": "Where the rows are, for a bound export. Present iff `query` \
                                is null. Values are verbatim cell.yaml — never \
                                profile-resolved, so a templated table ships as written.",
                "required": ["source"],
                "properties": {
                    "source": { "type": "string", "description": "The `sources:` key." },
                    "object": { "type": "string",
                                "description": "The declared warehouse object, or file/glob." },
                    "connection": { "type": "string",
                                    "description": "Connection alias; what it resolves to is \
                                                    profile, not contract." }
                }
            },
            "depends_on": { "type": "array", "items": { "type": "string" },
                "description": "Route keys of this export's selected parents within the cell \
                                (discovered cells)." },
            "depends_on_unselected": { "type": "integer",
                "description": "Parents left out by selection — a count, never names." },
            "deployed": {
                "type": "object",
                "description": "What the modeling tool says about this model's deployment \
                                (kind, cron, owner, tags, fingerprint, loaded intervals). \
                                Measured at `at`; outside the digest.",
                "required": ["at", "model", "kind", "fingerprint"],
                "properties": { "at": { "type": "string", "format": "date-time" } }
            },
            "probe": {
                "type": "object",
                "description": "Swap-time measurement against the rows this route serves \
                                (rows, coverage, values, null_rows, example_request). Absent \
                                until measured.",
                "required": ["at"],
                "properties": {
                    "at": { "type": "string", "format": "date-time" },
                    "null_rows": {
                        "type": "object",
                        "description": "Rows with a NULL in each grain column, keyed by column, \
                                        every grain column present (zeros included). Such rows \
                                        are returned by an unfiltered read but unreachable by \
                                        any grain filter: the grammar is equality-only and has \
                                        no NULL literal. `values[col].complete` speaks only for \
                                        the non-NULL value set. Present for exports with a grain.",
                        "additionalProperties": { "type": "integer" }
                    }
                }
            },
            "check": {
                "type": "object",
                "description": "What `datamk verify`'s live check measured for this export.",
                "required": ["at", "check", "grain", "rows"],
                "properties": {
                    "at": { "type": "string", "format": "date-time" },
                    "check": { "type": "string", "enum": ["grain_unique", "schema"],
                        "description": "`grain_unique` when a grain is declared (the schema \
                                        check ran too); `schema` for a grainless bound export: \
                                        declared columns exist with compatible types, `grain` \
                                        is empty and `distinct_grain` absent." },
                    "grain": { "type": "array", "items": { "type": "string" } },
                    "rows": { "type": "integer" },
                    "distinct_grain": { "type": "integer" },
                    "columns": column_census_schema(),
                    "null_rows": {
                        "type": "object",
                        "description": "Rows with a NULL in each grain column as `verify` saw \
                                        them, keyed by column, every grain column present \
                                        (zeros included). Absent only when the check predates \
                                        this measurement — never to mean zero. A NULL grain \
                                        value never fails the check; it is reported because no \
                                        grain filter can reach the row.",
                        "additionalProperties": { "type": "integer" }
                    }
                }
            },
            "semantic": { "type": "array", "items": semantic_dataset_schema(),
                "description": "Every Apache Ossie dataset bound to this route (ADR 0018 §7) \
                                — `[]` without a bound semantic model, or when nothing binds \
                                to this route." },
            "columns": { "type": "array", "items": { "type": "string" },
                "description": "`?view=index`/`?model=`/`?terms=` (without a route) only \
                                (item 2/3): declared column names, in order, no type, unit, \
                                description, or `from` — `schema`'s replacement in the index \
                                projection. Empty (omitted) on the full document." },
            "semantic_datasets": { "type": "array", "items": { "type": "string" },
                "description": "`?view=index`/`?model=`/`?terms=` (without a route) only: \
                                `model/dataset` names bound to this route — `semantic[]`'s \
                                replacement in the index projection. Empty (omitted) on the \
                                full document." }
        }
    })
}

/// One Ossie dataset (ADR 0018 §7) — shared by `exports[].semantic[]` and
/// `semantic_model.datasets[]`.
fn semantic_dataset_schema() -> Value {
    json!({
        "type": "object",
        "required": ["model", "dataset", "source"],
        "properties": {
            "model": { "type": "string" },
            "dataset": { "type": "string" },
            "source": { "type": "string" },
            "description": { "type": "string" },
            "ai_context": {},
            "custom_extensions": semantic_extensions_schema(),
            "from": from_schema("description, ai_context, fields"),
            "primary_key": { "type": "array", "items": { "type": "string" } },
            "primary_key_check": { "type": "string",
                "enum": ["matches", "no_grain", "absent", "error"],
                "description": "From a fresh `datamk verify` record; absent when none stands." },
            "routes": { "type": "array", "items": { "type": "string" },
                "description": "Every route bound; `[]` for a dataset `semantic_model` lists \
                                but nothing binds." },
            "fields": { "type": "array", "items": { "type": "object",
                "required": ["name", "dialects"],
                "properties": {
                    "name": { "type": "string" },
                    "expression": { "type": ["string", "null"],
                        "description": "The `ANSI_SQL` variant only; null without one." },
                    "dialects": { "type": "array", "items": { "type": "string" } },
                    "datatype": { "type": "string" },
                    "is_time": { "type": "boolean" },
                    "description": { "type": "string" },
                    "ai_context": {},
                    "custom_extensions": semantic_extensions_schema(),
                    "verified": { "type": "boolean",
                        "description": "From a fresh check; absent when none stands." },
                    "reason": { "type": "string", "enum": ["dialect", "function", "error"] }
                }}},
            "relationships": { "type": "array", "items": semantic_relationship_schema() },
            "metrics": { "type": "array", "items": semantic_metric_schema() },
            "metric_refs": { "type": "array", "items": { "type": "object",
                "required": ["name", "model"],
                "properties": { "name": { "type": "string" }, "model": { "type": "string" } } } }
        }
    })
}

fn semantic_relationship_schema() -> Value {
    json!({
        "type": "object",
        "required": ["name", "from", "to", "from_columns", "to_columns"],
        "properties": {
            "name": { "type": "string" },
            "from": { "type": "string" },
            "to": { "type": "string" },
            "from_columns": { "type": "array", "items": { "type": "string" } },
            "to_columns": { "type": "array", "items": { "type": "string" } },
            "from_route": { "type": "string" },
            "to_route": { "type": "string" },
            "ai_context": {},
            "custom_extensions": semantic_extensions_schema(),
            "status": { "type": "string", "enum": ["verified", "unbound", "error"] }
        }
    })
}

/// Ossie's `custom_extensions[]`, on every semantic object that declares one.
fn semantic_extensions_schema() -> Value {
    json!({
        "type": "array",
        "description": "As authored in the Ossie document; absent when none. `data` is a \
                        string (usually JSON) datamk never parses.",
        "items": { "type": "object",
            "required": ["vendor_name", "data"],
            "properties": {
                "vendor_name": { "type": "string" },
                "data": { "type": "string" }
            }}
    })
}

fn semantic_metric_schema() -> Value {
    json!({
        "type": "object",
        "required": ["name"],
        "properties": {
            "name": { "type": "string" },
            "expression": { "type": ["string", "null"],
                "description": "The `ANSI_SQL` variant only; null without one." },
            "datatype": { "type": "string" },
            "description": { "type": "string" },
            "ai_context": {},
            "custom_extensions": semantic_extensions_schema(),
            "status": { "type": "string",
                "enum": ["verified", "unverified:dialect", "unverified:unbound",
                    "unverified:ambiguous", "unverified:function", "error"] }
        }
    })
}

/// `exports[].check.columns`: its own function only because `export_schema`'s
/// one `json!` literal is at the macro's recursion limit.
fn column_census_schema() -> Value {
    json!({
        "type": "object",
        "description": "The column census, bound exports only: every declared \
                        column as `verify` saw it. `null_rows` always; for a \
                        non-grain column of at most 50 distinct non-NULL values, \
                        `distinct` and up to five `top_values` ({value, rows}, \
                        most frequent first, values rendered as text); above \
                        that, `distinct_over_50: true` and no values. \
                        `top_values` is withheld under --no-data. Absent on a \
                        materialized export and on a record that predates \
                        this measurement — and, served, unless `?include=check` \
                        asked for it (item 4); the portable `datamk context` \
                        artifact always inlines it when present.",
        "additionalProperties": {
            "type": "object",
            "required": ["null_rows"],
            "properties": {
                "null_rows": { "type": "integer" },
                "distinct": { "type": "integer" },
                "distinct_over_50": { "type": "boolean" },
                "top_values": { "type": "array", "items": {
                    "type": "object",
                    "required": ["value", "rows"],
                    "properties": { "value": { "type": "string" },
                                    "rows": { "type": "integer" } }
                } }
            }
        }
    })
}

/// `GET /context/{route}` (ADR 0012 §4, amended 2026-08-27): the document
/// narrowed to one export — the same schema, `exports[]` of length one and
/// `docs[]` reduced to the cell page and that export's. `route` is
/// enumerated from the discoverable exports, bound ones included.
fn context_export_path_item(all_routes: &[(String, Export)], terms_vocabulary: &[Value]) -> Value {
    let sections: Vec<Value> = super::INCLUDE_SECTIONS.iter().map(|s| json!(s)).collect();
    let routes: Vec<Value> = all_routes.iter().map(|(r, _)| json!(r)).collect();
    json!({
        "get": {
            "summary": "One export's slice of the context document",
            "description": "The same document as /context, with `exports[]` reduced to the \
                            named export and `docs[]` to the cell page plus that export's — \
                            for a consumer answering one question. Own ETag variant. \
                            Bound exports are addressable here even though they have no \
                            data route.",
            "parameters": [
                {
                    "name": "route",
                    "in": "path",
                    "required": true,
                    "description": "The export's route key (`name@major`).",
                    "schema": { "type": "string", "enum": routes }
                },
                {
                    "name": "include",
                    "in": "query",
                    "required": false,
                    "style": "form",
                    "explode": false,
                    "description": "As on /context: `docs` inlines the cell page and this \
                                    export's page — or, composed with `terms`, only the \
                                    selected terms' pages (ADR 0017 §3).",
                    "schema": { "type": "array", "items": { "type": "string", "enum": sections } }
                },
                {
                    "name": "terms",
                    "in": "query",
                    "required": false,
                    "style": "form",
                    "explode": false,
                    "description": "As on /context: resolves against the whole cell, not this \
                                    route's scope (ADR 0017 §3).",
                    "schema": { "type": "array", "items": { "type": "string",
                                                              "enum": terms_vocabulary } }
                }
            ],
            "responses": {
                "200": {
                    "description": "the context document, narrowed to one export",
                    "content": { "application/json": { "schema": context_schema() } }
                },
                "304": { "description": "not modified" },
                "400": { "description": "unknown query parameter; `include` section; or \
                                          `terms` token (see /context)" },
                "401": { "description": "missing or unknown bearer token (cell has access.roles)" },
                "403": { "description": "cell is not shareable, or the token's roles do not \
                                          include an allowed role" },
                "404": { "description": "no such export — the body names the routes that exist" }
            }
        }
    })
}

fn openapi_path_item() -> Value {
    json!({
        "get": {
            "summary": "This document",
            "responses": {
                "200": { "description": "the OpenAPI document" },
                "401": { "description": "missing or unknown bearer token (cell has access.roles)" },
                "403": { "description": "cell is not shareable, or the token's roles do not \
                                          include an allowed role" }
            }
        }
    })
}

fn path_item(export: &Export) -> Value {
    let mut params = vec![
        json!({ "name": "limit", "in": "query",
                "description": "Rows per page; values above the maximum are clamped.",
                "schema": { "type": "integer",
                            "maximum": super::MAX_LIMIT,
                            "default": super::DEFAULT_LIMIT } }),
        json!({ "name": "offset", "in": "query",
                "description": "Rows to skip; requests beyond the maximum are rejected (400).",
                "schema": { "type": "integer",
                            "maximum": super::MAX_OFFSET,
                            "default": 0 } }),
    ];
    for g in &export.grain {
        // ADR 0012 §7: grain params are typed from the declared schema, not
        // hardcoded `string`. A grain column with no declared type gets an
        // empty schema — no claim — never a fabricated one.
        let schema = export
            .schema
            .get(g)
            .map(|spec| openapi_type(&spec.ty))
            .unwrap_or_else(|| json!({}));
        params.push(json!({ "name": g, "in": "query",
                            "description": "Grain filter — exact equality only.",
                            "schema": schema }));
    }

    let mut props = Map::new();
    for (col, spec) in &export.schema {
        let mut prop = openapi_type(&spec.ty);
        // The meaning fields (ADR 0012 §3) ride the standard `description`
        // slot plus an x- extension for the structured unit — the context
        // document stays the primary surface; this keeps the two consistent.
        if let Some(d) = &spec.description {
            prop["description"] = json!(d);
        }
        if let Some(u) = &spec.unit {
            prop["x-datamk-unit"] = json!(u);
        }
        props.insert(col.clone(), prop);
    }

    json!({
        // The version and contract used to exist only as prose inside
        // `summary` — unreadable to the machines this document is for.
        "x-datamk-version": export.version,
        "x-datamk-contract": export.contract,
        "get": {
            "summary": format!("{} v{}", export.name, export.version),
            "parameters": params,
            // The real response surface (ADR 0012 §7) — what serve_export and
            // authorize() actually return, not just the happy path.
            "responses": {
                "200": {
                    "description": "rows",
                    "content": { "application/json": { "schema": {
                        "type": "array",
                        "items": { "type": "object", "properties": Value::Object(props) }
                    }}}
                },
                "400": { "description": "unknown or invalid query parameter (only grain columns, limit, and offset are accepted — exact equality only)" },
                "401": { "description": "missing or unknown bearer token (cell has access.roles)" },
                "403": { "description": "cell is not shareable, or the token's roles do not include an allowed role" },
                "404": { "description": "no such export route" },
                "500": { "description": "query execution failed" }
            }
        }
    })
}

fn openapi_type(ty: &str) -> Value {
    match ty.to_lowercase().as_str() {
        "string" | "varchar" | "text" => json!({ "type": "string" }),
        "int" | "integer" | "bigint" | "long" => json!({ "type": "integer" }),
        "decimal" | "numeric" | "double" | "float" => json!({ "type": "number" }),
        "bool" | "boolean" => json!({ "type": "boolean" }),
        "date" => json!({ "type": "string", "format": "date" }),
        "timestamp" => json!({ "type": "string", "format": "date-time" }),
        // ADR 0012 §7: an unknown declared type must not degrade to a
        // fabricated `string` — emit no type claim at all, and carry the
        // declared name so a reader can still see what the author wrote.
        _ => json!({ "x-datamk-declared-type": ty }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CellDef, ColumnSpec, Contract, Export, Visibility};
    use indexmap::IndexMap;

    fn export_with(name: &str, version: &str, visibility: Visibility) -> Export {
        let mut schema = IndexMap::new();
        schema.insert("order_date".to_string(), ColumnSpec::bare("date"));
        schema.insert("revenue".to_string(), ColumnSpec::bare("decimal"));
        Export {
            name: name.to_string(),
            version: version.to_string(),
            source: None,
            bind: None,
            description: None,
            docs: None,
            grain: vec!["order_date".to_string()],
            schema,
            freshness: None,
            visibility,
            contract: Contract::Experimental,
            from: Default::default(),
            discovered: None,
        }
    }

    #[test]
    fn openapi_type_maps_known_and_unknown_types() {
        assert_eq!(openapi_type("string"), json!({ "type": "string" }));
        assert_eq!(openapi_type("BIGINT"), json!({ "type": "integer" }));
        assert_eq!(openapi_type("decimal"), json!({ "type": "number" }));
        assert_eq!(openapi_type("boolean"), json!({ "type": "boolean" }));
        assert_eq!(
            openapi_type("date"),
            json!({ "type": "string", "format": "date" })
        );
        assert_eq!(
            openapi_type("timestamp"),
            json!({ "type": "string", "format": "date-time" })
        );
        // ADR 0012 §7: unknown types emit no type claim — never a fabricated
        // `string` — and carry the declared name for the reader.
        assert_eq!(
            openapi_type("blob"),
            json!({ "x-datamk-declared-type": "blob" })
        );
    }

    #[test]
    fn generate_emits_a_path_per_discoverable_export() {
        let def = CellDef {
            cell: "orders".to_string(),
            description: None,
            docs: None,
            sources: IndexMap::new(),
            transforms: vec![],
            interface: vec![
                export_with("orders_daily", "2.1.0", Visibility::Discoverable),
                export_with("internal", "1.0.0", Visibility::Private),
            ],
            access: Default::default(),
            discover: None,
            discovered_from: None,
            semantic_model: None,
            semantic: None,
            definitions_source: None,
            definitions: Vec::new(),
            definitions_file: None,
        };
        // The same shared route list `serve` and `/context` read (ADR 0012 §4).
        let routes = crate::context::discoverable_routes(&def).unwrap();
        let doc = generate(
            &def.cell,
            def.description.as_deref(),
            &routes,
            "digest123",
            "",
        );
        assert_eq!(doc["openapi"], "3.1.0");
        assert_eq!(doc["info"]["title"], "orders");
        // ADR 0012 §7: the version is the interface digest, not "0.0.0".
        assert_eq!(doc["info"]["version"], "digest123");

        let paths = doc["paths"].as_object().unwrap();
        // Discoverable export is routed on its major version; private one is omitted.
        assert!(paths.contains_key("/orders_daily@2"));
        assert!(!paths.contains_key("/internal@1"));
        // ADR 0013 §8: meta paths are always emitted alongside the one
        // discoverable data path.
        assert!(paths.contains_key("/"));
        assert!(paths.contains_key("/context"));
        assert!(paths.contains_key("/openapi.json"));
        assert!(paths.contains_key("/context/{route}"));
        assert_eq!(paths.len(), 5, "{:?}", paths.keys().collect::<Vec<_>>());

        let params = doc["paths"]["/orders_daily@2"]["get"]["parameters"]
            .as_array()
            .unwrap();
        let names: Vec<&str> = params.iter().map(|p| p["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"limit"));
        assert!(names.contains(&"offset"));
        // Grain columns become query params.
        assert!(names.contains(&"order_date"));

        // ADR 0012 §7: the grain param is typed from the declared schema
        // (`order_date: date`), not hardcoded `string`.
        let order_date = params.iter().find(|p| p["name"] == "order_date").unwrap();
        assert_eq!(
            order_date["schema"],
            json!({ "type": "string", "format": "date" })
        );

        // The real error surface is documented alongside the rows.
        let responses = &doc["paths"]["/orders_daily@2"]["get"]["responses"];
        for code in ["200", "400", "401", "403", "404", "500"] {
            assert!(responses.get(code).is_some(), "missing response {code}");
        }
    }

    /// The `/context` 200 used to be a bare description string, so nothing in
    /// the spec said the document had a `docs` key, a `binding`, or where
    /// `include=` content lands. Pinned to `ContextDocument`'s own field list
    /// so a new top-level key can't ship undocumented.
    #[test]
    fn context_schema_names_every_top_level_document_key() {
        let doc = generate("orders", None, &[], "digest123", "");
        let schema = &doc["paths"]["/context"]["get"]["responses"]["200"]["content"]
            ["application/json"]["schema"];
        let props = schema["properties"].as_object().unwrap();
        for key in [
            "datamk_context",
            "cell",
            "status",
            "grain_verified",
            "description",
            "from",
            "discovered_from",
            "exports",
            "upstreams",
            "definitions",
            "missing_terms",
            "definitions_request",
            "docs",
            "include_request",
            "index_request",
            "semantic_models",
            "semantic_matches",
            "build",
            "source_check",
            "freshness",
            "data",
            "notes",
            "included",
        ] {
            assert!(props.contains_key(key), "undocumented top-level key {key}");
        }
        assert_eq!(
            schema["properties"]["datamk_context"]["const"],
            json!(crate::context::DATAMK_CONTEXT_VERSION)
        );
        // The two fields the reported round-trips were lost on.
        let export = &props["exports"]["items"]["properties"];
        assert!(export.get("binding").is_some());
        assert!(export.get("probe").is_some() && export.get("check").is_some());
        // Issue #10: the NULL-grain measurement is documented on both
        // blocks, and required on neither (a pre-measurement check record
        // legitimately lacks it).
        assert!(export["probe"]["properties"].get("null_rows").is_some());
        assert!(export["check"]["properties"].get("null_rows").is_some());
        assert!(!export["check"]["required"]
            .as_array()
            .unwrap()
            .contains(&json!("null_rows")));
        // The census and the grainless `schema` check: `columns` and
        // `distinct_grain` are both optional on the wire, and the check
        // vocabulary names both checks that can run.
        assert!(export["check"]["properties"].get("columns").is_some());
        for optional in ["columns", "distinct_grain"] {
            assert!(!export["check"]["required"]
                .as_array()
                .unwrap()
                .contains(&json!(optional)));
        }
        assert_eq!(
            export["check"]["properties"]["check"]["enum"],
            json!(["grain_unique", "schema"])
        );
        // item 2: the index projection's replacements for `schema`/`semantic[]`.
        assert!(export.get("columns").is_some());
        assert!(export.get("semantic_datasets").is_some());
        // The measurement beside the freshness claim is documented, and the
        // claim's own description points at it.
        assert!(export.get("freshness_observed").is_some());
        assert!(export["freshness"]["description"]
            .as_str()
            .unwrap()
            .contains("freshness_observed"));
        assert!(
            export.get("from").is_some(),
            "per-field provenance is documented"
        );
        let docs_entry = &props["docs"]["items"]["properties"];
        assert!(
            docs_entry.get("content").is_some(),
            "the include=docs landing spot"
        );
        assert!(docs_entry.get("source_path").is_some());
        let definitions_entry = &props["definitions"]["items"]["properties"];
        assert!(definitions_entry.get("term").is_some());
        assert!(definitions_entry.get("aliases").is_some());
        assert!(definitions_entry.get("applies_to").is_some());
        assert!(
            docs_entry.get("path").is_none(),
            "the v1 name must not linger in the spec"
        );
        // The include= landing rule an agent otherwise learns by trial.
        let include_desc = doc["paths"]["/context"]["get"]["parameters"][0]["description"]
            .as_str()
            .unwrap();
        assert!(include_desc.contains("ON THE RECORDS"), "{include_desc}");
    }

    /// ADR 0018 §7: the Ossie context-document schema pieces, the `model`
    /// query parameter (and its 404), and the extended `terms` vocabulary —
    /// pinned the same way `context_schema_names_every_top_level_document_key`
    /// pins the rest of the shape.
    #[test]
    fn semantic_schema_and_model_param_are_documented() {
        let models = vec![crate::context::SemanticModelIndexDoc {
            name: "invoice".to_string(),
            description: None,
            file: "invoice.yaml".to_string(),
            datasets: 1,
            bound: 1,
            metrics: 0,
        }];
        let lookup = vec![crate::context::SemanticLookupEntry {
            token: "flight_spend".to_string(),
            kind: "dataset".to_string(),
            model: "invoice".to_string(),
            dataset: Some("flight_spend".to_string()),
            field: None,
            description: None,
            custom_extensions: vec![],
        }];
        let doc = generate_with_all(
            "orders",
            None,
            &[],
            &[],
            &[],
            &models,
            &lookup,
            "digest123",
            "",
        );

        let schema = &doc["paths"]["/context"]["get"]["responses"]["200"]["content"]
            ["application/json"]["schema"];
        let props = schema["properties"].as_object().unwrap();
        for key in [
            "semantic_models",
            "semantic",
            "semantic_model",
            "semantic_matches",
        ] {
            assert!(props.contains_key(key), "undocumented top-level key {key}");
        }
        let export_semantic = &props["exports"]["items"]["properties"]["semantic"];
        assert_eq!(export_semantic["type"], "array");

        let params = doc["paths"]["/context"]["get"]["parameters"]
            .as_array()
            .unwrap();
        let model_param = params.iter().find(|p| p["name"] == "model").unwrap();
        assert_eq!(model_param["schema"]["enum"], json!(["invoice"]));

        let responses = &doc["paths"]["/context"]["get"]["responses"];
        assert!(responses.get("404").is_some(), "unknown model must 404");

        // `terms`'s enum picks up the Ossie lookup token alongside any
        // `definitions:` vocabulary.
        let terms_param = params.iter().find(|p| p["name"] == "terms").unwrap();
        let enumerated: Vec<&str> = terms_param["schema"]["items"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(enumerated.contains(&"flight_spend"), "{enumerated:?}");

        // `/context/{route}` never accepts `model=`.
        let route_params = doc["paths"]["/context/{route}"]["get"]["parameters"]
            .as_array()
            .unwrap();
        assert!(!route_params.iter().any(|p| p["name"] == "model"));
    }

    /// Version and contract used to exist only as prose inside `summary`.
    #[test]
    fn data_path_items_carry_version_and_contract_as_extensions() {
        let def = CellDef {
            cell: "orders".to_string(),
            description: None,
            docs: None,
            sources: IndexMap::new(),
            transforms: vec![],
            interface: vec![export_with(
                "orders_daily",
                "2.1.0",
                Visibility::Discoverable,
            )],
            access: Default::default(),
            discover: None,
            discovered_from: None,
            semantic_model: None,
            semantic: None,
            definitions_source: None,
            definitions: Vec::new(),
            definitions_file: None,
        };
        let routes = crate::context::discoverable_routes(&def).unwrap();
        let doc = generate(&def.cell, None, &routes, "digest123", "");
        let item = &doc["paths"]["/orders_daily@2"];
        assert_eq!(item["x-datamk-version"], "2.1.0");
        assert_eq!(item["x-datamk-contract"], "experimental");
    }

    #[test]
    fn grain_param_without_a_declared_type_makes_no_type_claim() {
        let mut e = export_with("orders_daily", "2.1.0", Visibility::Discoverable);
        e.grain = vec!["undeclared_col".to_string()];
        let item = path_item(&e);
        let params = item["get"]["parameters"].as_array().unwrap();
        let p = params
            .iter()
            .find(|p| p["name"] == "undeclared_col")
            .unwrap();
        assert_eq!(p["schema"], json!({}));
    }

    /// ADR 0013 §8: meta paths are emitted even with zero data routes
    /// (`--no-data`, or a cell with no discoverable exports) — the honesty
    /// bug this ADR fixes: before, `--no-data` served `"paths": {}` while
    /// `/`, `/context`, `/openapi.json` were all live.
    #[test]
    fn generate_emits_meta_paths_with_zero_data_routes() {
        let doc = generate("orders", None, &[], "digest123", "");
        let paths = doc["paths"].as_object().unwrap();
        let keys: std::collections::BTreeSet<&str> = paths.keys().map(|k| k.as_str()).collect();
        let expected: std::collections::BTreeSet<&str> =
            ["/", "/context", "/context/{route}", "/openapi.json"]
                .into_iter()
                .collect();
        assert_eq!(keys, expected);
    }

    /// ADR 0013 §8: `/context`'s `include` parameter is documented from the
    /// same vocabulary constant `validate_include` enforces — a fixture in
    /// the mold of `context_query_block_claims_match_the_enforced_grammar`,
    /// so a change to either fails loudly.
    #[test]
    fn context_include_param_is_generated_from_the_shared_vocabulary() {
        let doc = generate("orders", None, &[], "digest123", "");
        let params = doc["paths"]["/context"]["get"]["parameters"]
            .as_array()
            .unwrap();
        assert_eq!(params.len(), 4, "{params:?}");
        let include = &params[0];
        assert_eq!(include["name"], "include");
        assert_eq!(include["style"], "form");
        assert_eq!(include["explode"], false);
        let enumerated: Vec<&str> = include["schema"]["items"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(enumerated, super::super::INCLUDE_SECTIONS.to_vec());
        assert_eq!(params[2]["name"], "model");

        // item 2: `view` is documented from the same shared-vocabulary
        // discipline as `include`.
        let view = &params[3];
        assert_eq!(view["name"], "view");
        let view_enum: Vec<&str> = view["schema"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(view_enum, super::super::VIEW_SECTIONS.to_vec());

        let responses = &doc["paths"]["/context"]["get"]["responses"];
        for code in ["200", "304", "400", "401", "403", "404"] {
            assert!(responses.get(code).is_some(), "missing response {code}");
        }
    }

    /// ADR 0017 §6: `terms`'s `enum` is generated from the cell's own
    /// definitions — term then alias, declared order — the same
    /// vocabulary `serve::resolve_terms` matches against.
    #[test]
    fn context_terms_param_is_generated_from_the_cells_definitions_in_declared_order() {
        let def = CellDef {
            cell: "orders".to_string(),
            description: None,
            docs: None,
            sources: IndexMap::new(),
            transforms: vec![],
            interface: vec![],
            access: Default::default(),
            discover: None,
            discovered_from: None,
            semantic_model: None,
            semantic: None,
            definitions_source: None,
            definitions: vec![
                serde_yaml::from_str(
                    "term: net_revenue\naliases: [nr, revenue_net]\ndescription: d\n",
                )
                .unwrap(),
                serde_yaml::from_str("term: active_customer\ndescription: d\n").unwrap(),
            ],
            definitions_file: None,
        };
        let doc = generate_with_all(
            &def.cell,
            None,
            &[],
            &[],
            &def.definitions,
            &[],
            &[],
            "digest123",
            "",
        );
        let params = doc["paths"]["/context"]["get"]["parameters"]
            .as_array()
            .unwrap();
        let terms = params.iter().find(|p| p["name"] == "terms").unwrap();
        assert_eq!(terms["style"], "form");
        assert_eq!(terms["explode"], false);
        let enumerated: Vec<&str> = terms["schema"]["items"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(
            enumerated,
            vec!["net_revenue", "nr", "revenue_net", "active_customer"]
        );

        // /context/{route} carries the identical parameter.
        let route_params = doc["paths"]["/context/{route}"]["get"]["parameters"]
            .as_array()
            .unwrap();
        let route_terms = route_params.iter().find(|p| p["name"] == "terms").unwrap();
        assert_eq!(
            route_terms["schema"]["items"]["enum"],
            terms["schema"]["items"]["enum"]
        );
    }

    /// A non-empty `base_path` adds `servers` and leaves path keys alone
    /// (ADR 0014) — the mount lives in `servers[0].url`, never folded into a
    /// contract-derived route key.
    #[test]
    fn base_path_adds_servers_without_touching_path_keys() {
        let doc = generate("orders", None, &[], "digest123", "/weather");
        assert_eq!(doc["servers"], json!([{ "url": "/weather" }]));
        assert!(doc["paths"].as_object().unwrap().contains_key("/context"));

        let unmounted = generate("orders", None, &[], "digest123", "");
        assert!(unmounted.get("servers").is_none(), "{unmounted}");
    }
}
