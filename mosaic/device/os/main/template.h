// Placeholders in packages: {{path}}, $value, $live, $each, $if and $unless. See mosaic/docs/apps.md. The server
// checks packages with the same rules (mosaic/server/src/template.rs), and both pass
// mosaic/contracts/template.json. Plain C, tested by ./dev test os.
#pragma once

#include "cJSON.h"

// A copy of `template` with its placeholders filled in from `data`. NULL if its condition leaves it out.
cJSON *template_expand(const cJSON *template, const cJSON *data);
