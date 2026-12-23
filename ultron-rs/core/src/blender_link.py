# Ultron's end inside Blender (Blender only understands Python). Written by ultron.exe, loaded when Ultron opens Blender.
# It does the actions of a fixed list sent by Ultron (core/src/blender.rs) and nothing else: no code is ever received.
# They talk through files in Ultron's data folder: job-N.json in, done-N.json out, alive.json while Blender is open.
import json, math, os, sys, time, traceback
import bpy, bmesh
from mathutils import Euler, Matrix, Vector

DIR = sys.argv[sys.argv.index("--") + 1]
STATE = {"last": "", "beat": 0.0}
SHAPES = ("cube", "sphere", "ball", "cylinder", "cone", "torus", "plane", "circle", "monkey", "mesh")


class Problem(Exception):
    pass


def write(name, value):
    path = os.path.join(DIR, name)
    with open(path + ".tmp", "w", encoding="utf-8") as f:
        json.dump(value, f)
    os.replace(path + ".tmp", path)


def window():
    wins = bpy.context.window_manager.windows
    return bpy.context.temp_override(window=wins[0], screen=wins[0].screen) if len(wins) else bpy.context.temp_override()


def col(hexa):
    c = [int(hexa[i:i + 2], 16) / 255 for i in (1, 3, 5)]
    return tuple(x / 12.92 if x <= 0.04045 else ((x + 0.055) / 1.055) ** 2.4 for x in c) + (1.0,)


def family(o):
    """The object and what belongs to it: a model made of parts is an empty with the parts under it."""
    return [o] + list(o.children_recursive)


def box(o):
    pts = [k.matrix_world @ Vector(c) for k in family(o) if solid(k) for c in k.bound_box] or [o.matrix_world.translation]
    return Vector(map(min, zip(*pts))), Vector(map(max, zip(*pts)))


def solid(o):
    return o.type in {"MESH", "FONT", "CURVE", "SURFACE", "META"}


def find(what, need=None):
    """The objects called `what`: a name, "last", "selected", "all", or a word such as "cube" or "camera"."""
    objs = list(bpy.context.scene.objects)
    w = str(what or "last").strip().lower()
    if w == "all":
        found = [o for o in objs if not o.parent and any(solid(k) for k in family(o))]
    elif w == "everything":
        found = objs
    elif w == "selected":
        found = [o for o in objs if o.select_get()]
    elif w == "last":
        o = bpy.context.scene.objects.get(STATE["last"]) or bpy.context.view_layer.objects.active
        found = [o] if o and o.name in bpy.context.scene.objects else []
    else:
        found = [o for o in objs if o.name.lower() == w] or \
                [o for o in objs if str(o.get("ultron_shape", "")).lower() == w or o.type.lower() == w][-1:] or \
                [o for o in objs if w in o.name.lower()][-1:]
    if need:
        found = [k for o in found for k in family(o) if need(k)]
        found = list(dict.fromkeys(found))
    if not found:
        raise Problem("nothing is called \"%s\" in the scene" % what if w not in ("all", "everything", "selected", "last") else "nothing to work on in the scene")
    return found


def named(what):
    try:
        return find(what)
    except Problem:
        return []


def torus(bm, r1=1.0, r2=0.3, n=48, m=16):
    rings = [[bm.verts.new(((r1 + r2 * math.cos(b)) * math.cos(a), (r1 + r2 * math.cos(b)) * math.sin(a), r2 * math.sin(b)))
              for b in (2 * math.pi * j / m for j in range(m))] for a in (2 * math.pi * i / n for i in range(n))]
    for i in range(n):
        for j in range(m):
            bm.faces.new((rings[i][j], rings[(i + 1) % n][j], rings[(i + 1) % n][(j + 1) % m], rings[i][(j + 1) % m]))


def make_mesh(shape, name, a):
    me, bm = bpy.data.meshes.new(name), bmesh.new()
    round_ = shape in ("sphere", "ball", "torus")
    if shape == "cube":
        bmesh.ops.create_cube(bm, size=2)
    elif shape in ("sphere", "ball"):
        bmesh.ops.create_uvsphere(bm, u_segments=32, v_segments=16, radius=1)
    elif shape in ("cylinder", "cone"):
        bmesh.ops.create_cone(bm, cap_ends=True, segments=int(a.get("sides", 32)), radius1=1, radius2=1 if shape == "cylinder" else 0, depth=2)
    elif shape == "circle":
        bmesh.ops.create_circle(bm, cap_ends=True, segments=int(a.get("sides", 32)), radius=1)
    elif shape == "plane":
        bmesh.ops.create_grid(bm, x_segments=1, y_segments=1, size=1)
    elif shape == "monkey":
        bmesh.ops.create_monkey(bm)
    elif shape == "torus":
        torus(bm)
    else:
        verts = [bm.verts.new(p) for p in a["points"]]
        for f in a["faces"]:
            try:
                bm.faces.new([verts[i] for i in f])
            except ValueError:
                pass  # the same face twice
        bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.to_mesh(me)
    bm.free()
    if round_:
        for p in me.polygons:
            p.use_smooth = True
    return me


def free_place(o, way=1):
    """Beside what is already there, not inside it."""
    others = [box(x) for x in bpy.context.scene.objects if x not in family(o) and solid(x)]
    for _ in range(200):
        bpy.context.view_layer.update()
        lo, hi = box(o)
        hit = [b for b in others if all(lo[i] < b[1][i] - 1e-4 and hi[i] > b[0][i] + 1e-4 for i in range(3))]
        if not hit:
            return
        gap = min(0.5, 0.15 + (hi.x - lo.x) * 0.2)
        o.location.x += max(b[1].x for b in hit) - lo.x + gap if way > 0 else min(b[0].x for b in hit) - hi.x - gap


def place(o, a):
    if "rot" in a:
        o.rotation_mode = "XYZ"
        o.rotation_euler = Euler([math.radians(d) for d in a["rot"]])
    if "size" in a and any(solid(k) for k in family(o)):  # the real size, in metres
        bpy.context.view_layer.update()
        s = a["size"]
        now = o.dimensions if solid(o) else box(o)[1] - box(o)[0]
        if isinstance(s, list):
            o.scale = [o.scale[i] * s[i] / now[i] if now[i] > 1e-6 else o.scale[i] for i in range(3)]
        elif max(now) > 1e-6:
            o.scale = [c * s / max(now) for c in o.scale]
    if "by" in a and not named(a["by"]):  # an AI may name something that isn't there: any free place will do
        a = {k: v for k, v in a.items() if k != "by"}
        free_place(o)
    if "on" in a:  # in the middle of the top of another object
        bpy.context.view_layer.update()
        under, mine = box(find(a["on"], None)[0]), box(o)
        for i in (0, 1):
            o.location[i] += (under[0][i] + under[1][i] - mine[0][i] - mine[1][i]) / 2
        o.location.z += under[1].z - mine[0].z
    elif "by" in a:  # beside another object, on the same ground
        bpy.context.view_layer.update()
        side = a.get("side", "right")
        near, mine = box(find(a["by"], None)[0]), box(o)
        axis, way = (0, -1 if side == "left" else 1) if side in ("left", "right") else (1, -1 if side == "front" else 1)
        gap = 0.2 + (mine[1][axis] - mine[0][axis]) * 0.25
        o.location[axis] += near[1][axis] - mine[0][axis] + gap if way > 0 else near[0][axis] - mine[1][axis] - gap
        o.location[1 - axis] += (near[0][1 - axis] + near[1][1 - axis] - mine[0][1 - axis] - mine[1][1 - axis]) / 2
        o.location.z += near[0].z - mine[0].z
        free_place(o, -1 if side == "left" else 1)
    elif "at" in a:
        o.location = a["at"]


def aim(o, target):
    d = Vector(target) - o.location
    if d.length > 1e-6:
        o.rotation_mode = "XYZ"
        o.rotation_euler = d.to_track_quat("-Z", "Y").to_euler()


def pick(objs):
    for o in bpy.context.scene.objects:
        o.select_set(o in objs)
    bpy.context.view_layer.objects.active = objs[-1]
    STATE["last"] = objs[-1].name


def put_in(data, name):
    o = bpy.data.objects.new(name, data)
    bpy.context.scene.collection.objects.link(o)
    return o


def do_add(a):
    shape = a["shape"]
    name = a.get("name") or shape.capitalize()
    if shape in SHAPES:
        o = put_in(make_mesh(shape, name, a), name)
    elif shape == "text":
        c = bpy.data.curves.new(name, "FONT")
        c.body, c.extrude, c.align_x, c.align_y = a.get("text", "Ultron"), 0.08, "CENTER", "CENTER"
        o = put_in(c, name)
        o.rotation_euler = (math.radians(90), 0, 0)
    elif shape == "camera":
        o = put_in(bpy.data.cameras.new(name), name)
        o.location = (7, -7, 5)
        bpy.context.scene.camera = o
    elif shape in ("light", "sun", "spot", "area"):
        l = bpy.data.lights.new(name, {"light": "POINT"}.get(shape, shape.upper()))
        l.energy = a.get("power", 3 if shape == "sun" else 1000)
        if "color" in a:
            l.color = col(a["color"])[:3]
        o = put_in(l, name)
        o.location = (4, -4, 6)
    else:
        o = put_in(None, name)
    o["ultron_shape"] = shape
    place(o, a)
    if o.type in ("CAMERA", "LIGHT") and "rot" not in a:
        aim(o, a.get("look", (0, 0, 0)))
    if solid(o):
        if not any(k in a for k in ("at", "on", "by")):
            free_place(o)
        if any(k in a for k in ("color", "metal", "rough", "glow", "glass")):
            paint([o], a)
    pick([o])


def do_sculpt(a):
    """The sculptor's model (core/src/sculptor.rs, raw): points, colours, triangles."""
    import numpy as np
    with open(a["path"], "rb") as f:
        b = f.read()
    n, t = (int(x) for x in np.frombuffer(b, "<u4", 2, 4))
    if b[:4] != b"ULT3" or len(b) != 12 + n * 15 + t * 12:
        raise Problem("the model is damaged")
    me = bpy.data.meshes.new(a["name"])
    me.vertices.add(n)
    me.vertices.foreach_set("co", np.frombuffer(b, "<f4", n * 3, 12))
    me.loops.add(t * 3)
    me.loops.foreach_set("vertex_index", np.frombuffer(b, "<u4", t * 3, 12 + n * 15).astype("i4"))
    me.polygons.add(t)
    me.polygons.foreach_set("loop_start", np.arange(0, t * 3, 3, dtype="i4"))
    me.polygons.foreach_set("use_smooth", np.ones(t, dtype=bool))
    c = np.ones((n, 4), dtype="f4")
    c[:, :3] = np.frombuffer(b, "u1", n * 3, 12 + n * 12).reshape(n, 3) / 255
    me.color_attributes.new("Color", "BYTE_COLOR", "POINT").data.foreach_set("color_srgb", c.ravel())
    me.update(calc_edges=True)
    me.validate()
    o = put_in(me, a["name"])
    o["ultron_shape"] = "model"
    paint([o], {"rough": 0.8})
    tree = o.active_material.node_tree
    paints = tree.nodes.new("ShaderNodeVertexColor")
    paints.layer_name = "Color"
    paints.location = (-300, 300)
    b = next((x for x in tree.nodes if x.type == "BSDF_PRINCIPLED"), None)
    if b:
        tree.links.new(paints.outputs["Color"], b.inputs["Base Color"])
    free_place(o)
    pick([o])


def do_build(a):
    """A model made of parts, under one handle with its name: it moves, grows and goes away as one."""
    top = put_in(None, a["name"])
    top.empty_display_size = 0.2
    top["ultron_shape"] = a["name"].lower()
    for p in a["parts"]:
        do_add(dict(p, at=p.get("at", [0, 0, 0])))
        bpy.context.scene.objects[STATE["last"]].parent = top
    if "scale" in a:
        top.scale = [a["scale"]] * 3
    place(top, a)
    if not any(k in a for k in ("at", "on", "by")):
        free_place(top)
    pick([top])


def paint(objs, a):
    m = bpy.data.materials.new("Ultron")
    if not m.use_nodes:
        m.use_nodes = True
    b = next((n for n in m.node_tree.nodes if n.type == "BSDF_PRINCIPLED"), None)

    def put(names, v):
        for n in names:
            if b and n in b.inputs:
                b.inputs[n].default_value = v
                return
    if "color" in a:
        m.diffuse_color = col(a["color"])
        put(["Base Color"], col(a["color"]))
    if "metal" in a:
        m.metallic = a["metal"]
        put(["Metallic"], a["metal"])
    if "rough" in a:
        m.roughness = a["rough"]
        put(["Roughness"], a["rough"])
    if a.get("glow"):
        put(["Emission Color", "Emission"], col(a.get("color", "#ffffff")))
        put(["Emission Strength"], a["glow"])
    if a.get("glass"):
        put(["Transmission Weight", "Transmission"], 1.0)
        if "rough" not in a:
            put(["Roughness"], 0.05)
    for o in objs:
        o.data.materials.clear()
        o.data.materials.append(m)


def main_parts(top):
    """"Make the house red": its walls, not its windows. The biggest part, and those with the same colour."""
    parts = [k for k in family(top) if solid(k)]
    if not parts:
        return []
    look = lambda o: tuple(round(x, 3) for x in o.active_material.diffuse_color) if o.active_material else None
    volume = lambda o: (lambda d: d.x * d.y * d.z)(box(o)[1] - box(o)[0])
    return [k for k in parts if look(k) == look(max(parts, key=volume))]


def do_paint(a):
    tops = find(a.get("what"), None)
    objs = [k for o in tops for k in ([o] if solid(o) else main_parts(o))]
    if not objs:
        raise Problem("that can't have a colour")
    paint(objs, a)
    pick(tops)


def do_change(a):
    objs = find(a.get("what"))
    for o in objs:
        place(o, a)
        if "move" in a:
            o.location = o.location + Vector(a["move"])
        if "scale" in a:
            s = a["scale"] if isinstance(a["scale"], list) else [a["scale"]] * 3
            o.scale = [o.scale[i] * s[i] for i in range(3)]
        if "turn" in a:
            r = Euler([math.radians(d) for d in a["turn"]]).to_matrix().to_4x4()
            bpy.context.view_layer.update()
            loc = Matrix.Translation(o.matrix_world.translation)
            o.matrix_world = loc @ r @ loc.inverted() @ o.matrix_world
        if "look" in a:
            aim(o, a["look"])
        if "power" in a and o.type == "LIGHT":
            o.data.energy = a["power"]
        if "text" in a and o.type == "FONT":
            o.data.body = a["text"]
    if a.get("name"):
        objs[0].name = a["name"]
    pick(objs)


def do_copy(a):
    new = []
    for o in find(a.get("what")):
        for i in range(int(a.get("times", 1))):
            twins = {}
            for k in family(o):
                c = twins[k] = k.copy()
                if k.data:
                    c.data = k.data.copy()
                if k.parent in twins:
                    c.parent = twins[k.parent]
                bpy.context.scene.collection.objects.link(c)
            c = twins[o]
            if "offset" in a:
                c.location = o.location + Vector(a["offset"]) * (i + 1)
            elif any(solid(k) for k in family(c)):
                free_place(c)
            new.append(c)
    pick(new)


def do_delete(a):
    for o in dict.fromkeys(k for o in find(a.get("what")) for k in family(o)):
        bpy.data.objects.remove(o, do_unlink=True)
    STATE["last"] = ""


def do_smooth(a):
    objs = find(a.get("what"), lambda o: o.type == "MESH")
    for o in objs:
        for p in o.data.polygons:
            p.use_smooth = True
    pick(find(a.get("what")))


def do_modify(a):
    k = a["kind"]
    objs = find(a.get("what"), lambda o: o.type == "MESH")
    for o in objs:
        size = max(o.dimensions) or 1
        if k == "bevel":
            m = o.modifiers.new("Bevel", "BEVEL")
            m.width, m.segments = a.get("amount", size * 0.05), int(a.get("count", 3))
        elif k == "subdivide":
            m = o.modifiers.new("Subdivision", "SUBSURF")
            m.levels = m.render_levels = min(int(a.get("count", 2)), 4)
            for p in o.data.polygons:
                p.use_smooth = True
        elif k == "mirror":
            m = o.modifiers.new("Mirror", "MIRROR")
            m.use_axis = [x == a.get("axis", "x") for x in "xyz"]
            if a.get("with"):
                m.mirror_object = find(a["with"])[0]
        elif k == "array":
            m = o.modifiers.new("Array", "ARRAY")
            m.count = int(a.get("count", 3))
            if "offset" in a:
                m.use_relative_offset, m.use_constant_offset = False, True
                m.constant_offset_displace = a["offset"]
            else:
                m.relative_offset_displace = [1.2 if x == a.get("axis", "x") else 0 for x in "xyz"]
        elif k == "thicken":
            o.modifiers.new("Solidify", "SOLIDIFY").thickness = a.get("amount", size * 0.05)
        elif k == "wireframe":
            o.modifiers.new("Wireframe", "WIREFRAME").thickness = a.get("amount", size * 0.03)
        elif k in ("cut", "join", "intersect"):
            tool = find(a.get("with"), lambda x: x.type == "MESH" and x is not o)[0]
            m = o.modifiers.new("Boolean", "BOOLEAN")
            m.operation = {"cut": "DIFFERENCE", "join": "UNION", "intersect": "INTERSECT"}[k]
            m.object = tool
            tool.hide_render = True
            tool.display_type = "WIRE"
    pick(find(a.get("what")))


def do_animate(a):
    sc = bpy.context.scene
    f1, f2 = int(a.get("from", 1)), int(a.get("to", 100))
    objs = find(a.get("what"))
    for o in objs:
        o.rotation_mode = "XYZ"
        for path, key in (("location", "move"), ("rotation_euler", "turn"), ("scale", "scale")):
            if key not in a:
                continue
            start = Vector(getattr(o, path))
            v = a[key]
            if key == "move":
                end = start + Vector(v)
            elif key == "turn":
                end = start + Vector([math.radians(d) for d in v])
            else:
                end = Vector([start[i] * (v[i] if isinstance(v, list) else v) for i in range(3)])
            o.keyframe_insert(path, frame=f1)
            setattr(o, path, end)
            o.keyframe_insert(path, frame=f2)
            setattr(o, path, start)
    sc.frame_start, sc.frame_end = min(sc.frame_start, f1), max(f2, f1 + 1)
    sc.frame_set(f1)
    pick(objs)


def do_scene(a):
    sc = bpy.context.scene
    if "background" in a:
        if not sc.world:
            sc.world = bpy.data.worlds.new("World")
        w = sc.world
        w.color = col(a["background"])[:3]
        if not w.use_nodes:
            w.use_nodes = True
        for n in w.node_tree.nodes:
            if n.type == "BACKGROUND":
                n.inputs["Color"].default_value = col(a["background"])


def do_view(a):
    kind = {"rendered": "RENDERED", "material": "MATERIAL", "solid": "SOLID", "wireframe": "WIREFRAME"}.get(a.get("show"))
    for w in bpy.context.window_manager.windows:
        for area in w.screen.areas:
            if area.type == "VIEW_3D":
                if kind:
                    area.spaces.active.shading.type = kind
                if a.get("frame"):
                    region = next((r for r in area.regions if r.type == "WINDOW"), None)
                    with bpy.context.temp_override(window=w, area=area, region=region):
                        bpy.ops.view3d.view_all()


def do_fresh(_):
    """Blender just started for a task: the cube every new file begins with goes away, if nobody touched it."""
    o = bpy.data.objects.get("Cube")
    if not bpy.data.filepath and not bpy.data.is_dirty and o and o.type == "MESH" and len(o.data.vertices) == 8 and o.location.length < 1e-6:
        bpy.data.objects.remove(o, do_unlink=True)


def prepare_render():
    """A picture needs a camera and a light. What the owner set up isn't changed."""
    sc = bpy.context.scene
    bpy.context.view_layer.update()
    things = [box(o) for o in sc.objects if solid(o) and not o.hide_render]
    if not things:
        raise Problem("there is nothing to render in the scene")
    lo = Vector([min(b[0][i] for b in things) for i in range(3)])
    hi = Vector([max(b[1][i] for b in things) for i in range(3)])
    mid, far = (lo + hi) / 2, max((hi - lo).length, 1)
    cam = sc.camera
    mine = cam and (cam.get("ultron_auto") or (cam.name == "Camera" and not bpy.data.filepath and (cam.location - Vector((7.3589, -6.9258, 4.9583))).length < 0.01))
    if not cam or mine:
        if not cam:
            cam = put_in(bpy.data.cameras.new("Camera"), "Camera")
            sc.camera = cam
        cam["ultron_auto"] = 1
        cam.location = mid + Vector((0.62, -0.62, 0.42)).normalized() * far * 2.7
        cam.data.clip_end = max(cam.data.clip_end, far * 10)
        aim(cam, mid)
    # no light, or only the weak one every new file begins with: a sun from the side of the camera
    lights = [o for o in sc.objects if o.type == "LIGHT" and not o.hide_render]
    first = lambda o: o.name == "Light" and not bpy.data.filepath and (o.location - Vector((4.0762, 1.0055, 5.9039))).length < 0.01
    sun = next((o for o in lights if o.get("ultron_auto")), None)
    if sun or all(first(o) for o in lights):
        sun = sun or put_in(bpy.data.lights.new("Sun", "SUN"), "Sun")
        sun["ultron_auto"] = 1
        sun.data.energy = 3
        sun.location = mid + Vector((-0.35, -1, 1.1)) * far
        aim(sun, mid)


def do_render(a):
    prepare_render()
    r = bpy.context.scene.render
    keep = r.filepath, r.image_settings.file_format
    try:
        r.filepath = a["path"]
        r.image_settings.file_format = "PNG"
        bpy.ops.render.render(write_still=True)
    finally:
        r.filepath, r.image_settings.file_format = keep
    if not os.path.exists(a["path"]):
        raise Problem("Blender didn't write the picture")


def do_save(a):
    if bpy.data.filepath:
        bpy.ops.wm.save_mainfile()
    else:
        bpy.ops.wm.save_as_mainfile(filepath=a["path"])
    STATE["file"] = bpy.data.filepath


def do_export(a):
    p, k = a["path"], a["as"]
    if k == "glb":
        bpy.ops.export_scene.gltf(filepath=p, export_format="GLB")
    elif k == "fbx":
        bpy.ops.export_scene.fbx(filepath=p)
    elif k == "obj":
        bpy.ops.wm.obj_export(filepath=p)
    elif hasattr(bpy.ops.wm, "stl_export") and "stl_export" in dir(bpy.ops.wm):
        bpy.ops.wm.stl_export(filepath=p)
    else:
        bpy.ops.export_mesh.stl(filepath=p)


def do_undo(_):
    STATE["last"] = ""
    if not bpy.ops.ed.undo.poll() or "CANCELLED" in bpy.ops.ed.undo():
        raise Problem("there is nothing to undo")


def do_redo(_):
    if not bpy.ops.ed.redo.poll() or "CANCELLED" in bpy.ops.ed.redo():
        raise Problem("there is nothing to redo")


def scene():
    bpy.context.view_layer.update()
    act = bpy.context.view_layer.objects.active
    # the parts of a model come after the models themselves
    objs = sorted(bpy.context.scene.objects, key=lambda o: o.parent is None)
    r = lambda v: [round(x, 2) for x in v]
    return {"count": len(objs), "file": os.path.basename(bpy.data.filepath), "active": act.name if act else "",
            "objects": [{"name": o.name, "type": o.type.lower(), "at": r(o.matrix_world.translation), "size": r(box(o)[1] - box(o)[0]),
                         **({"part_of": o.parent.name} if o.parent else {})} for o in objs[-40:]]}


ACTIONS = {"add": do_add, "build": do_build, "sculpt": do_sculpt, "paint": do_paint, "change": do_change, "copy": do_copy, "delete": do_delete, "smooth": do_smooth,
           "modify": do_modify, "animate": do_animate, "scene": do_scene, "view": do_view, "fresh": do_fresh, "render": do_render,
           "save": do_save, "export": do_export, "undo": do_undo, "redo": do_redo, "info": lambda a: None}
QUIET = {"info", "undo", "redo", "save", "export", "view", "render"}  # no undo step of their own


def run(actions):
    changed, at = False, ""
    try:
        with window():
            if any(a["do"] != "info" for a in actions) and bpy.context.mode != "OBJECT" and bpy.context.view_layer.objects.active:
                bpy.ops.object.mode_set(mode="OBJECT")
            for a in actions:
                at = a["do"]
                changed = changed or at not in QUIET
                ACTIONS[at](a)
                bpy.context.view_layer.update()
            if changed:
                bpy.ops.ed.undo_push(message="Ultron")
        return {"ok": True, "scene": scene(), "last": STATE["last"], "saved": STATE.get("file", "")}
    except Exception as e:
        if not isinstance(e, Problem):
            traceback.print_exc()
        if changed:  # half a job is worse than none: back to before
            try:
                with window():
                    bpy.ops.ed.undo_push(message="Ultron")
                    bpy.ops.ed.undo()
            except Exception:
                traceback.print_exc()
        return {"ok": False, "error": "%s: %s" % (at, str(e).strip()[:300])}


def tick():
    try:
        now = time.time()
        if now - STATE["beat"] > 1:
            STATE["beat"] = now
            write("alive.json", {"pid": os.getpid(), "version": bpy.app.version_string})
        for f in sorted(os.listdir(DIR)):
            if f.startswith("job-") and f.endswith(".json"):
                mine = os.path.join(DIR, f + ".taken")
                try:
                    os.rename(os.path.join(DIR, f), mine)
                except OSError:
                    continue  # another Blender took it
                with open(mine, encoding="utf-8") as h:
                    actions = json.load(h)
                os.remove(mine)
                write(f.replace("job-", "done-"), run(actions))
    except Exception:
        traceback.print_exc()
    return 0.2


if bpy.app.background:  # tests: no window, one job after another until "quit" appears
    while not os.path.exists(os.path.join(DIR, "quit")):
        tick()
        time.sleep(0.05)
else:
    bpy.app.timers.register(tick, first_interval=0.5, persistent=True)
