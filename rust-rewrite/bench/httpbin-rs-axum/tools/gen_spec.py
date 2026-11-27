"""Generates src/spec.json (the /spec.json Swagger document) from the
docstrings of httpbin's core.py, following flasgger 0.9.7.1's get_specs and
get_apispecs (read from the venv). It parses the source with ast and never
imports httpbin.

Usage: ../httpbin-py/.venv/bin/python tools/gen_spec.py > src/spec.json
"""

import ast
import json
import re
import sys
from pathlib import Path

import yaml

CORE = Path(__file__).resolve().parents[2] / "httpbin-py" / "httpbin" / "core.py"

source = CORE.read_text()
tree = ast.parse(source)
version = (CORE.parent / "VERSION").read_text().strip()

# The `template` dict literal in core.py, with the version filled in.
template = None
for node in tree.body:
    if isinstance(node, ast.Assign) and getattr(node.targets[0], "id", None) == "template":
        text = ast.get_source_segment(source, node.value).replace("version,", repr(version) + ",")
        template = eval(text, {})
consts = {}
for node in tree.body:
    if isinstance(node, ast.Assign) and isinstance(node.value, ast.List):
        name = getattr(node.targets[0], "id", None)
        if name:
            consts[name] = [e.value for e in node.value.elts]


def route_info(decorator):
    if not (isinstance(decorator, ast.Call) and getattr(decorator.func, "attr", None) == "route"):
        return None
    rule = decorator.args[0].value
    methods = ["GET"]
    for kw in decorator.keywords:
        if kw.arg == "methods":
            if isinstance(kw.value, ast.Name):
                methods = consts[kw.value.id]
            else:
                methods = [e.value for e in kw.value.elts]
    return rule, methods


OPTIONAL_FIELDS = ["tags", "consumes", "produces", "schemes", "security",
                   "deprecated", "operationId", "externalDocs"]
HTTP_METHODS = ["get", "post", "put", "delete"]


def merge_specs(target, source):
    """flasgger.utils.merge_specs: nested dicts merged, lists extended."""
    for key, value in source.items():
        if isinstance(value, dict):
            merge_specs(target.setdefault(key, {}), value)
        elif isinstance(value, list):
            target.setdefault(key, []).extend(value)
        else:
            target[key] = value


def parse_docstring(doc):
    """flasgger.utils.parse_docstring with NO_SANITIZER: the first line,
    the raw lines up to "---", and the YAML after it."""
    yaml_sep = doc.find("---")
    if yaml_sep == -1:
        return doc, None, None
    line_feed = doc.find("\n")
    if line_feed == -1:
        return None, None, None
    return doc[:line_feed], doc[line_feed + 1:yaml_sep], yaml.safe_load(doc[yaml_sep + 4:])


def operation_for(verb, doc):
    """One operation as flasgger's get_specs and get_apispecs build it, or
    None for a view flasgger leaves out (no YAML in its docstring)."""
    summary, description, doc_swag = parse_docstring(doc)
    if not doc_swag:
        return None
    swag = {"definitions": {}}
    merge_specs(swag, doc_swag)
    if summary:
        swag["summary"] = summary
    if description:
        swag["description"] = description
    params = swag.get("parameters", [])
    if verb in swag:
        if len(params) == 0 and verb in HTTP_METHODS:
            params = swag[verb].get("parameters", [])
    responses = None
    if "responses" in swag:
        responses = {str(k): v for k, v in swag.get("responses", {}).items()}
    operation = {}
    if swag.get("summary"):
        operation["summary"] = swag["summary"]
    if swag.get("description"):
        operation["description"] = swag["description"]
    if responses:
        operation["responses"] = responses
    if len(params) > 0:
        operation["parameters"] = params
    for key in OPTIONAL_FIELDS:
        if key in swag:
            value = swag[key]
            if key in ("produces", "consumes") and not isinstance(value, (list, tuple)):
                value = [value]
            operation[key] = value
    return operation


paths = {}
for node in tree.body:
    if not isinstance(node, ast.FunctionDef):
        continue
    routes = [r for r in (route_info(d) for d in node.decorator_list) if r]
    if not routes:
        continue
    # inspect.getdoc, as flasgger reads it
    doc = ast.get_docstring(node, clean=True) or ""
    for rule, methods in routes:
        path = re.sub(r"(<([^<>]*:)?([^<>]*)>)", lambda m: "{%s}" % m.group(3), rule)
        for method in methods:
            operation = operation_for(method.lower(), doc)
            if operation is not None:
                paths.setdefault(path, {})[method.lower()] = operation

spec = dict(template)
spec["paths"] = paths
spec["definitions"] = {}
json.dump(spec, sys.stdout, sort_keys=True, indent=2, default=str)
sys.stdout.write("\n")
