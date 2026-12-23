"""Generates spec.json for the Go port from the YAML in httpbin's view
docstrings, following what flasgger does at runtime: one operation per
method (HEAD and OPTIONS left out) of every route whose docstring has a
"---" YAML section.

It only reads httpbin/core.py (with ast and PyYAML); it does not import or
run the Flask app.

Usage: python gen/gen_spec.py ../httpbin-py/httpbin > spec.json
"""

import ast
import inspect
import json
import os
import re
import sys

import yaml

# flasgger only takes per-verb parameters for these four (base.py http_methods).
HTTP_METHODS = ("get", "post", "put", "delete")
OPTIONAL_FIELDS = ("components", "consumes", "deprecated", "externalDocs",
                   "operationId", "produces", "schemes", "security", "servers",
                   "tags")

src_dir = sys.argv[1]
source = open(os.path.join(src_dir, "core.py")).read()
version = open(os.path.join(src_dir, "VERSION")).read().strip()
tree = ast.parse(source)
module_env = {}

# Module-level lists such as BODY_ECHO_METHODS and AUTH_METHODS.
for node in tree.body:
    if isinstance(node, ast.Assign) and len(node.targets) == 1 \
            and isinstance(node.targets[0], ast.Name):
        try:
            module_env[node.targets[0].id] = ast.literal_eval(node.value)
        except ValueError:
            pass


def route_args(decorator):
    """(rule, methods) of an @app.route(...) decorator, or None."""
    if not (isinstance(decorator, ast.Call)
            and isinstance(decorator.func, ast.Attribute)
            and decorator.func.attr == "route"):
        return None
    rule = ast.literal_eval(decorator.args[0])
    methods = ["GET"]
    for kw in decorator.keywords:
        if kw.arg == "methods":
            if isinstance(kw.value, ast.Name):
                methods = module_env[kw.value.id]
            else:
                methods = ast.literal_eval(kw.value)
    return rule, list(methods)


paths = {}
for node in tree.body:
    if not isinstance(node, ast.FunctionDef):
        continue
    doc = ast.get_docstring(node)
    routes = [r for r in (route_args(d) for d in node.decorator_list) if r]
    # Decorators apply bottom-up, so the last one registers first.
    routes.reverse()
    if not routes or not doc:
        continue
    doc = inspect.cleandoc(doc)
    yaml_sep = doc.find("---")
    if yaml_sep == -1:
        continue
    line_feed = doc.find("\n")
    summary = doc[:line_feed]
    description = doc[line_feed + 1:yaml_sep]
    swag = yaml.safe_load(doc[yaml_sep + 4:]) or {}
    for rule, methods in routes:
        srule = rule
        for arg in re.findall(r"(<([^<>]*:)?([^<>]*)>)", srule):
            srule = srule.replace(arg[0], "{%s}" % arg[2])
        for method in methods:
            verb = method.lower()
            if verb in ("head", "options"):
                continue
            params = swag.get("parameters", [])
            if verb in swag and not params and verb in HTTP_METHODS:
                params = swag[verb].get("parameters", [])
            operation = {}
            if summary:
                operation["summary"] = summary
            if description:
                operation["description"] = description
            if "responses" in swag:
                responses = {str(k): v for k, v in swag["responses"].items()}
                if responses:
                    operation["responses"] = responses
            if params:
                operation["parameters"] = params
            for key in OPTIONAL_FIELDS:
                if key in swag:
                    value = swag[key]
                    if key in ("produces", "consumes") and not isinstance(value, (list, tuple)):
                        value = [value]
                    operation[key] = value
            paths.setdefault(srule, {}).setdefault(verb, {}).update(operation)

spec = {
    "swagger": "2.0",
    "info": {
        "title": "httpbin.org",
        "description": (
            "A simple HTTP Request & Response Service."
            "<br/> <br/> <b>Run locally: </b> build it from "
            '<a href="https://github.com/postmanlabs/httpbin">the repository</a>.'
        ),
        "contact": {
            "responsibleOrganization": "Kenneth Reitz",
            "responsibleDeveloper": "Kenneth Reitz",
            "email": "me@kennethreitz.org",
            "url": "https://kennethreitz.org",
        },
        "version": version,
    },
    "host": "httpbin.org",
    "basePath": "/",
    "schemes": ["https"],
    "protocol": "https",
    "tags": [
        {"name": "HTTP Methods", "description": "Testing different HTTP verbs"},
        {"name": "Auth", "description": "Auth methods"},
        {"name": "Status codes", "description": "Generates responses with given status code"},
        {"name": "Request inspection", "description": "Inspect the request data"},
        {"name": "Response inspection", "description": "Inspect the response data like caching and headers"},
        {"name": "Response formats", "description": "Returns responses in different data formats"},
        {"name": "Dynamic data", "description": "Generates random and dynamic data"},
        {"name": "Cookies", "description": "Creates, reads and deletes Cookies"},
        {"name": "Images", "description": "Returns different image formats"},
        {"name": "Redirects", "description": "Returns different redirect responses"},
        {"name": "Anything", "description": "Returns anything that is passed to request"},
    ],
    "paths": paths,
    "definitions": {},
}
sys.stdout.write(json.dumps(spec, indent=2, sort_keys=True) + "\n")
