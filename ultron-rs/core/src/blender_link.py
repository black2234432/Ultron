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
    deps = bpy.context.evaluated_depsgraph_get() if any(m.type == "ARMATURE" for k in family(o) if solid(k) for m in k.modifiers) else None
    here = lambda k: k.evaluated_get(deps) if deps else k  # a skeleton moves its mesh
    pts = [k.matrix_world @ Vector(c) for k in family(o) if solid(k) for c in here(k).bound_box] or [o.matrix_world.translation]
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


def moves(o):
    """Its own animation, or the one of its shape."""
    keys = getattr(o.data, "shape_keys", None)
    return [x.animation_data.action for x in (o, keys) if x and x.animation_data and x.animation_data.action]


def do_bring(a):
    """A model from the library (core/src/library.rs), a .glb file: 2 m at its longest, on the ground, playing if it is animated."""
    sc = bpy.context.scene
    before, rate = set(bpy.data.objects), (sc.render.fps, sc.render.fps_base)
    bpy.ops.import_scene.gltf(filepath=a["path"])
    new = [o for o in bpy.data.objects if o not in before]
    for o in [o for o in new if o.type in ("CAMERA", "LIGHT")]:
        new.remove(o)
        bpy.data.objects.remove(o, do_unlink=True)
    sc.render.fps, sc.render.fps_base = rate
    if not any(solid(o) and not o.hide_get() for o in new):
        raise Problem("the model is empty")
    root = put_in(None, a["name"])
    root["ultron_shape"] = "model"
    for o in new:
        if o.parent is None:
            o.parent = root
    runs = [m.frame_range for o in new for m in moves(o)]
    if runs:
        first, last = int(min(r[0] for r in runs)), int(math.ceil(max(r[1] for r in runs)))
        sc.frame_start, sc.frame_end = max(0, first), max(first + 1, min(last, first + 480))
        sc.frame_set(sc.frame_start)
    bpy.context.view_layer.update()
    low, high = box(root)
    size = max(high - low)
    if not 1e-9 < size < 1e12:
        raise Problem("the model is empty")
    k = 2 / size
    root.scale = (k, k, k)
    root.location = (-(low.x + high.x) / 2 * k, -(low.y + high.y) / 2 * k, -low.z * k)
    bpy.context.view_layer.update()
    free_place(root)
    pick([root])
    if runs:
        playing(True)


MOTIONS = ("fly", "spin", "bounce", "float", "swim", "walk", "dance", "shake", "sway", "grow", "alive", "none")


def shape_of(o):
    """The points of a sculpted model, and what bends them: which are thin (wings), its long side, its height."""
    import numpy as np
    from mathutils.bvhtree import BVHTree
    from mathutils.kdtree import KDTree
    me = o.data
    n = len(me.vertices)
    p, e = np.zeros(n * 3), np.zeros(len(me.edges) * 2, "i4")
    me.vertices.foreach_get("co", p)
    me.edges.foreach_get("vertices", e)
    p, e = p.reshape(n, 3), e.reshape(-1, 2)
    lo, hi = p.min(0), p.max(0)
    size = max(hi - lo) or 1.0
    near = np.maximum(np.bincount(e.ravel(), minlength=n), 1)[:, None]

    def smooth(d, times):
        for _ in range(times):
            t = np.zeros_like(d)
            np.add.at(t, e[:, 0], d[e[:, 1]])
            np.add.at(t, e[:, 1], d[e[:, 0]])
            d = (d + t / near) / 2
        return d

    flat = p[:, :2] - p[:, :2].mean(0)
    w, v = np.linalg.eigh(flat.T @ flat)
    s = {"p": p, "lo": lo, "h": hi[2] - lo[2] or 1.0, "size": size, "smooth": smooth, "long": v[:, 1], "short": v[:, 0], "u": flat @ v[:, 1], "v": flat @ v[:, 0]}

    def wings():
        tree = BVHTree.FromPolygons([x.co for x in me.vertices], [list(f.vertices) for f in me.polygons])
        thick = np.ones(n)
        for i, x in enumerate(me.vertices):
            q = x.co - x.normal * size * 1e-3
            hit = tree.ray_cast(q, -x.normal, size)
            thick[i] = hit[3] / size if hit[0] else 1
        thick = smooth(thick[:, None], 6)[:, 0]
        core = np.nonzero(thick > 0.09)[0]
        if len(core) < 20:
            return np.zeros((n, 3))
        kd = KDTree(len(core))
        for i in core:
            kd.insert(p[i], int(i))
        kd.balance()
        arm = np.array([p[i] - p[kd.find(p[i])[1]] for i in range(n)])
        up = np.clip((p[:, 2] - lo[2]) / s["h"] * 2.5 - 0.9, 0, 1)  # legs and feet stay where they are
        return smooth(arm * up[:, None], 12)
    s["wings"] = wings
    return s


def still(o):
    """Takes a motion away: the object is back as it was."""
    if "ultron_rest" in o:
        r = list(o["ultron_rest"])
        o.animation_data_clear()
        o.location, o.rotation_euler, o.scale = r[:3], r[3:6], r[6:]
        del o["ultron_rest"]
    keys = o.data.shape_keys if o.type == "MESH" else None
    if keys and all(k.name == "Basis" or k.name.startswith("Ultron ") for k in keys.key_blocks):
        keys.animation_data_clear()
        o.shape_key_clear()


def do_motion(a):
    """The thing moves by itself, in a loop: as a whole, and (a sculpted model) its wings, legs and body bend."""
    import numpy as np
    sc, kind = bpy.context.scene, a["kind"]
    objs = find(a.get("what"))
    fps = sc.render.fps / sc.render.fps_base
    frames = max(24, int(round(a.get("seconds", 4) * fps / 2)) * 2)
    for o in objs:
        o.rotation_mode = "XYZ"
        still(o)
        if kind == "none":
            continue
        bpy.context.view_layer.update()
        low, high = box(o)
        tall, wide = high.z - low.z, max(high.x - low.x, high.y - low.y)
        big = max(tall, wide)
        loc, rot, scl = Vector(o.location), Vector(o.rotation_euler), Vector(o.scale)
        o["ultron_rest"] = [*loc, *rot, *scl]
        keys = []  # (shape key, its value at time t from 0 to 1)
        tau = 2 * math.pi
        if o.type == "MESH" and len(o.data.vertices) >= 500 and not o.data.shape_keys and kind not in ("spin", "bounce", "float", "shake", "grow"):
            s = shape_of(o)
            p = s["p"]
            o.shape_key_add(name="Basis", from_mix=False)

            def key(name, move, value):
                k = o.shape_key_add(name="Ultron " + name, from_mix=False)
                k.slider_min, k.slider_max = -1, 1
                k.data.foreach_set("co", (p + move).ravel())
                keys.append((k, value))
            up = np.array([0, 0, 1.0])
            z = ((p[:, 2] - s["lo"][2]) / s["h"])[:, None]
            along, across = (np.array([*s[k], 0.0]) for k in ("long", "short"))
            u, v = s["u"][:, None], s["v"][:, None]
            if kind == "fly":
                arm = s["wings"]()
                flat = arm * [1, 1, 0]
                far = np.linalg.norm(flat, axis=1)[:, None]

                def flap(deg):
                    r = math.radians(deg)
                    return up * far * math.sin(r) - flat * (1 - math.cos(r))
                key("wings up", flap(38), lambda t: max(0, math.sin(tau * 3 * t)))
                key("wings down", flap(-32), lambda t: max(0, -math.sin(tau * 3 * t)))
            elif kind == "swim":
                w = u / (np.ptp(u) or 1) * tau * 0.9
                most = across * s["size"] * 0.07 * (0.35 + np.abs(u) / (np.abs(u).max() or 1))
                key("wave 1", most * np.sin(w), lambda t: math.cos(tau * 2 * t))
                key("wave 2", most * np.cos(w), lambda t: math.sin(tau * 2 * t))
            elif kind == "walk":
                # on two legs it goes across its wide side, on four along its long one
                two = s["h"] > 1.2 * np.ptp(u)
                ahead, side = (across, np.sign(u)) if two else (along, np.sign(u * v))
                leg = np.clip(1 - z / 0.42, 0, 1) ** 1.3
                step = s["smooth"](ahead * leg * side * s["h"] * 0.13, 10)
                lift = s["smooth"](up * leg * side * s["h"] * 0.045, 10)
                key("step", step, lambda t: math.sin(tau * 4 * t))
                key("lift", np.abs(lift) * (side > 0), lambda t: max(0, math.cos(tau * 4 * t)))
                key("lift 2", np.abs(lift) * (side < 0), lambda t: max(0, -math.cos(tau * 4 * t)))
            elif kind == "dance":
                r = (z - 0.35) * math.radians(28)
                c, d = p[:, :1] - p[:, :1].mean(), p[:, 1:2] - p[:, 1:2].mean()
                key("twist", np.hstack([-d * np.sin(r), c * np.sin(r), z * 0]), lambda t: math.sin(tau * 2 * t))
                key("lean", along * z ** 1.5 * s["h"] * 0.13, lambda t: math.sin(tau * 4 * t))
            else:
                key("lean", along * z ** 2 * s["h"] * (0.16 if kind == "sway" else 0.045), lambda t: math.sin(tau * (2 if kind == "sway" else 1) * t))
                key("breath", (np.hstack([p[:, :2] - p[:, :2].mean(0), z * 0])) * 0.035 * np.sin(np.pi * np.clip(z, 0, 1)), lambda t: math.sin(tau * 2 * t))

        def pose(t):
            x = tau * t
            at, turn, size = Vector(), Vector(), Vector((1, 1, 1))
            if kind == "fly":
                at.z = tall * 0.35 + big * 0.09 * math.sin(x * 3 - 1.9)
                at.x, at.y = big * 0.12 * math.sin(x), big * 0.08 * math.sin(x * 2)
                turn = Vector((0.07 * math.sin(x), 0.06 * math.sin(x * 2), 0.12 * math.sin(x)))
            elif kind == "spin":
                turn.z = x
            elif kind == "bounce":
                j = abs(math.sin(x))
                q = max(0, 1 - j * 4) * 0.16
                at.z, size = tall * 0.5 * j, Vector((1 + q / 2, 1 + q / 2, 1 - q))
            elif kind == "float":
                at.z, turn.z = big * (0.14 + 0.08 * math.sin(x)), 0.2 * math.sin(x)
            elif kind == "swim":
                at.z, turn.z = big * (0.25 + 0.05 * math.sin(x)), 0.1 * math.sin(x)
            elif kind == "walk":
                at.z, turn.y = tall * 0.02 * abs(math.sin(x * 4)), 0.035 * math.sin(x * 4)
            elif kind == "dance":
                at.z, turn.z = tall * 0.07 * abs(math.sin(x * 4)), 0.35 * math.sin(x)
            elif kind == "shake":
                at.x, turn.z = big * 0.02 * math.sin(x * 12), 0.05 * math.sin(x * 10)
            elif kind == "grow":
                g = max(0.01, min(1, t / 0.6))
                g = g + 0.12 * math.sin(math.pi * g) if g < 1 else 1
                size = Vector((g, g, g))
            elif not keys:  # alive, sway: things that can't bend
                turn.y, size = (0.12 if kind == "sway" else 0.03) * math.sin(x), Vector((1, 1, 1 + 0.02 * math.sin(x * 2)))
            return at, turn, size
        for i in range(0, frames + 1, 2):
            t, f = i / frames, i + 1
            at, turn, size = pose(t)
            o.location, o.rotation_euler = loc + at, rot + turn
            o.scale = [scl[k] * size[k] for k in range(3)]
            for path in ("location", "rotation_euler", "scale"):
                o.keyframe_insert(path, frame=f)
            for k, value in keys:
                k.value = value(t)
                k.keyframe_insert("value", frame=f)
    if kind != "none":
        sc.frame_start, sc.frame_end = 1, frames
    sc.frame_set(1)
    pick(objs)
    playing(kind != "none")


def playing(on):
    for w in bpy.context.window_manager.windows:
        if w.screen.is_animation_playing != on:
            with bpy.context.temp_override(window=w, screen=w.screen):
                bpy.ops.screen.animation_play()
        break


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


def prepare_render(frames=None):
    """A picture needs a camera and a light. What the owner set up isn't changed."""
    sc = bpy.context.scene
    things, now_ = [], sc.frame_current
    for f in frames or [now_]:  # a film: everywhere the things go
        if f != sc.frame_current:
            sc.frame_set(f)
        bpy.context.view_layer.update()
        things += [box(o) for o in sc.objects if solid(o) and not o.hide_render]
    if frames:
        sc.frame_set(now_)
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


def do_film(a):
    """The animation as a small video."""
    sc = bpy.context.scene
    if not any(moves(x) for x in sc.objects):
        raise Problem("nothing moves in the scene yet")
    first, last = sc.frame_start, sc.frame_end
    prepare_render(range(first, last + 1, max(1, (last - first) // 12)))
    r, im = sc.render, sc.render.image_settings
    keep = r.filepath, r.resolution_percentage, im.file_format
    # a hundred pictures: each with less light samples than a single one
    fine = [(x, n, getattr(x, n)) for x, n in ((getattr(sc, "eevee", None), "taa_render_samples"), (getattr(sc, "cycles", None), "samples")) if hasattr(x, n)]
    media = getattr(im, "media_type", None)
    try:
        if media is not None:
            im.media_type = "VIDEO"
        im.file_format = "FFMPEG"
        r.ffmpeg.format, r.ffmpeg.codec, r.ffmpeg.constant_rate_factor = "MPEG4", "H264", "HIGH"
        r.filepath, r.use_file_extension = a["path"], True
        r.resolution_percentage = max(10, min(100, int(100 * 960 / r.resolution_x)))
        for x, n, v in fine:
            setattr(x, n, min(v, 8))
        bpy.ops.render.render(animation=True)
    finally:
        if media is not None:
            im.media_type = media
        r.filepath, r.resolution_percentage, im.file_format = keep
        for x, n, v in fine:
            setattr(x, n, v)
    if not os.path.exists(a["path"]):
        raise Problem("Blender didn't write the video")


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


ACTIONS = {"add": do_add, "build": do_build, "sculpt": do_sculpt, "bring": do_bring, "motion": do_motion, "paint": do_paint, "change": do_change, "copy": do_copy, "delete": do_delete, "smooth": do_smooth,
           "modify": do_modify, "animate": do_animate, "scene": do_scene, "view": do_view, "fresh": do_fresh, "render": do_render, "film": do_film,
           "save": do_save, "export": do_export, "undo": do_undo, "redo": do_redo, "info": lambda a: None}
QUIET = {"info", "undo", "redo", "save", "export", "view", "render", "film"}  # no undo step of their own


# ------------------------------------------------------------------ Ultron working by hand (core/src/live.rs)
# He moves the mouse and presses the keys himself; these say what is on screen, check each step, and put right what went wrong.
LIVE = {"until": 0.0, "keys": "", "text": "", "draw": None, "rig": "", "turn": 0.0, "off": 0.0, "extras": None}


def view3d():
    w = bpy.context.window_manager.windows[0]
    areas = [a for a in w.screen.areas if a.type == "VIEW_3D"]
    if not areas:
        raise Problem("there is no 3D view on the screen")
    a = max(areas, key=lambda a: a.width * a.height)
    return w, a, next(r for r in a.regions if r.type == "WINDOW")


def in_view():
    w, a, r = view3d()
    return bpy.context.temp_override(window=w, screen=w.screen, area=a, region=r)


def draw_words():
    import blf
    r = bpy.context.region
    y = 46
    for text, size, colour in ((LIVE["text"], 20, (1, 1, 1, 1)), (LIVE["keys"], 30, (1, 0.16, 0.12, 1))):
        if text:
            try:
                blf.size(0, size)
            except TypeError:  # before Blender 4
                blf.size(0, size, 72)
            blf.enable(0, blf.SHADOW)
            blf.shadow(0, 5, 0, 0, 0, 0.9)
            blf.color(0, *colour)
            blf.position(0, max(10, (r.width - blf.dimensions(0, text)[0]) / 2), y, 0)
            blf.draw(0, text)
            blf.disable(0, blf.SHADOW)
            y += 38


def words(a):
    LIVE["keys"], LIVE["text"] = a.get("keys", ""), a.get("text", "")
    if not LIVE["draw"]:
        LIVE["draw"] = bpy.types.SpaceView3D.draw_handler_add(draw_words, (), "WINDOW", "POST_PIXEL")
    view3d()[1].tag_redraw()


def live_ready(a):
    """Object mode, nothing selected, a free place for the new model, and the view on it."""
    if bpy.context.mode != "OBJECT" and bpy.context.view_layer.objects.active:
        bpy.ops.object.mode_set(mode="OBJECT")
    for o in bpy.context.scene.objects:
        o.select_set(False)
    bpy.context.scene.cursor.location = (0, 0, 0)
    bpy.context.scene.tool_settings.mesh_select_mode = (True, False, False)
    bpy.context.scene.tool_settings.use_snap = False
    bpy.context.scene.tool_settings.use_proportional_edit = False
    w, area, _ = view3d()
    s = area.spaces.active
    s.shading.type = "SOLID"
    s.shading.color_type = "MATERIAL"
    s.shading.show_cavity = True
    s.show_region_ui = False
    v = s.region_3d
    v.view_perspective = "PERSP"
    v.view_rotation = Euler([math.radians(d) for d in a["turn"]]).to_quaternion()
    there = [box(o)[1].x for o in bpy.context.scene.objects if solid(o)]
    LIVE["off"] = round(max(there) + a["wide"], 1) if there else 0.0
    v.view_location, v.view_distance = Vector(a["look"]) + Vector((LIVE["off"], 0, 0)), a["far"]
    if LIVE["extras"] is None:  # the camera and the lamps would be in the way
        LIVE["extras"], s.overlay.show_extras = s.overlay.show_extras, False
    with in_view():
        bpy.ops.wm.tool_set_by_id(name="builtin.select_box")
    return {"off": LIVE["off"]}


def live_look(a):
    """Where things are, as parts of the window (0 to 1, from its top left corner)."""
    from bpy_extras.view3d_utils import location_3d_to_region_2d
    w, area, r = view3d()
    v = area.spaces.active
    act = bpy.context.view_layer.objects.active
    lang = bpy.app.translations.pgettext_iface
    places = []
    for p in a.get("points", []):
        q = location_3d_to_region_2d(r, v.region_3d, Vector(p))
        ok = q and 0 <= q.x < r.width and 0 <= q.y < r.height
        places.append([(r.x + q.x) / w.width, 1 - (r.y + q.y) / w.height] if ok else None)
    return {"mode": bpy.context.mode, "active": act.name if act else "", "type": act.type if act else "", "count": len(bpy.context.scene.objects),
            "points": len(act.data.vertices) if act and act.type == "MESH" else 0, "picked": bool(act and act.select_get()),
            "window": [w.width, w.height], "view": [r.x / w.width, 1 - (r.y + r.height) / w.height, r.width / w.width, r.height / w.height],
            "places": places, "words": [lang(x) for x in a.get("words", [])], "xray": v.shading.show_xray, "version": list(bpy.app.version)}


def live_rig(a):
    """The skeleton so far: exactly the first `count` points of `points` (x, y, z, thickness, the point it grows from).
    What isn't so is put right; `pick` is the point selected afterwards."""
    pts, name = a["points"][:a["count"]], a["name"]
    o = bpy.context.scene.objects.get(LIVE["rig"]) if a["count"] > 1 else None
    act = bpy.context.view_layer.objects.active
    if o is None and act and act.type == "MESH" and act.name == a.get("take") and bpy.context.mode == "EDIT_MESH":
        o = act
    right = o is not None and act == o and bpy.context.mode == "EDIT_MESH"
    if not right:
        if bpy.context.mode != "OBJECT" and act:
            bpy.ops.object.mode_set(mode="OBJECT")
        if o is None:
            o = put_in(bpy.data.meshes.new(name), name)
        pick([o])
        bpy.ops.object.mode_set(mode="EDIT")
    LIVE["rig"] = o.name = o.data.name = name
    LIVE["rig"] = o.name
    if not o.modifiers:
        o.location = (LIVE["off"], 0, 0)
        m = o.modifiers.new("Mirror", "MIRROR")
        m.use_clip, m.merge_threshold = False, 0.001
        m = o.modifiers.new("Skin", "SKIN")
        m.use_smooth_shade, m.branch_smoothing = True, 0.6
    bm = bmesh.from_edit_mesh(o.data)
    skin = bm.verts.layers.skin.verify()
    bm.verts.ensure_lookup_table()
    order, left = [], list(bm.verts)
    for p in pts:
        v = min(left, key=lambda v: (v.co - Vector(p[:3])).length, default=None)
        if v is None or (v.co - Vector(p[:3])).length > 0.004 or abs(v[skin].radius[0] - p[3]) > max(0.003, p[3] * 0.03):
            break
        left.remove(v)
        order.append(v)
    joined = len(order) == len(pts) and not left and all(p[4] < 0 or bm.edges.get((order[p[4]], order[i])) for i, p in enumerate(pts)) and len(bm.edges) == len(pts) - 1
    if not joined:
        right = False
        bm.clear()
        skin = bm.verts.layers.skin.verify()
        order = [bm.verts.new(p[:3]) for p in pts]
        for i, p in enumerate(pts):
            if p[4] >= 0:
                bm.edges.new((order[p[4]], order[i]))
    for i, v in enumerate(order):
        v.co = pts[i][:3]
        v[skin].radius = (pts[i][3], pts[i][3])
        v[skin].use_root = i == 0
        v.select = False
    bm.select_flush(False)
    now = order[a.get("pick", len(order) - 1)]
    now.select = True
    bm.select_history.clear()
    bm.select_history.add(now)
    bmesh.update_edit_mesh(o.data)
    return {"right": right}


def live_picked(a):
    """Did the mouse select this point, and only it?"""
    o = bpy.context.view_layer.objects.active
    if bpy.context.mode != "EDIT_MESH":
        return {"right": False}
    got = [v.co for v in bmesh.from_edit_mesh(o.data).verts if v.select]
    return {"right": len(got) == 1 and (got[0] - Vector(a["point"])).length < 0.004}


def surface(name):
    from mathutils.bvhtree import BVHTree
    o = bpy.context.scene.objects[name]
    return BVHTree.FromObject(o, bpy.context.evaluated_depsgraph_get()), o


def live_dress(a):
    """The skeleton becomes a body: smooth, with scales, in its colours."""
    if bpy.context.mode != "OBJECT":
        bpy.ops.object.mode_set(mode="OBJECT")
    o = bpy.context.scene.objects[LIVE["rig"]]
    sub = [m for m in o.modifiers if m.type == "SUBSURF"]
    right = len(sub) == 1 and sub[0].levels == a["smooth"]
    for m in sub[1:]:
        o.modifiers.remove(m)
    m = sub[0] if sub else o.modifiers.new("Subdivision", "SUBSURF")
    m.levels = m.render_levels = a["smooth"]
    if a.get("scales"):
        t = bpy.data.textures.new("Scales", "VORONOI")
        t.noise_scale = a["scales"]
        d = o.modifiers.new("Scales", "DISPLACE")
        d.texture, d.texture_coords, d.strength, d.mid_level = t, "LOCAL", -0.02, 0.3
    if a.get("color"):
        paint([o], {"color": a["color"], "rough": 0.42})
        tree = o.active_material.node_tree
        b = next((n for n in tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
        if b and a.get("belly"):  # lighter underneath
            geo, xyz, half, ramp = (tree.nodes.new(k) for k in ("ShaderNodeNewGeometry", "ShaderNodeSeparateXYZ", "ShaderNodeMath", "ShaderNodeValToRGB"))
            for i, n in enumerate((geo, xyz, half, ramp)):
                n.location = (-900 + i * 200, 300)
            half.operation = "MULTIPLY_ADD"
            half.inputs[1].default_value = half.inputs[2].default_value = 0.5
            ramp.color_ramp.elements[0].position, ramp.color_ramp.elements[0].color = 0.08, col(a["belly"])
            ramp.color_ramp.elements[1].position, ramp.color_ramp.elements[1].color = 0.3, col(a["color"])
            tree.links.new(geo.outputs["Normal"], xyz.inputs[0])
            tree.links.new(xyz.outputs["Z"], half.inputs[0])
            tree.links.new(half.outputs[0], ramp.inputs[0])
            tree.links.new(ramp.outputs[0], b.inputs["Base Color"])
    pick([o])
    bpy.ops.ed.undo_push(message="Ultron")
    return {"right": right}


def live_sheet(a):
    """A thin skin between points, on both sides (wings). Called again, it grows."""
    o = bpy.context.scene.objects.get(LIVE.get("sheet", "")) if a.get("more") else None
    bm = bmesh.new()
    if o:
        bm.from_mesh(o.data)
    rows = [[bm.verts.new(p) for p in row] for row in a["rows"]]
    for r, q in zip(rows, rows[1:]):
        for i in range(len(r) - 1):
            f = list(dict.fromkeys((r[i], q[i], q[i + 1], r[i + 1])))
            bm.faces.new(f).smooth = True
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=0.001)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    if not o:
        o = put_in(bpy.data.meshes.new(a["name"]), a["name"])
        o.location.x = LIVE["off"]
        o.modifiers.new("Mirror", "MIRROR")
        o.modifiers.new("Solidify", "SOLIDIFY").thickness = 0.014
        paint([o], {"color": a["color"], "rough": 0.6})
    bm.to_mesh(o.data)
    bm.free()
    LIVE["sheet"] = o.name
    pick([o])
    return {"name": o.name}


def live_spikes(a):
    """Cones standing on the body: each one starts on its surface, wherever that really is."""
    tree, _ = surface(LIVE["rig"])
    o = bpy.context.scene.objects.get(LIVE.get("spikes", "")) if a.get("more") else None
    bm = bmesh.new()
    if o:
        bm.from_mesh(o.data)
    n = 10
    for at, way, long, wide in a["cones"]:
        way = Vector(way).normalized()
        hit = tree.find_nearest(Vector(at))[0] or Vector(at)
        base = hit - way * (long * 0.1 + wide)
        turn = way.to_track_quat("Z", "Y").to_matrix()
        ring = [bm.verts.new(base + turn @ Vector((wide * math.cos(2 * math.pi * i / n), wide * math.sin(2 * math.pi * i / n), 0))) for i in range(n)]
        tip = bm.verts.new(base + way * (long * 1.1 + wide))
        for i in range(n):
            bm.faces.new((ring[i], ring[(i + 1) % n], tip)).smooth = True
    if not o:
        o = put_in(bpy.data.meshes.new(a["name"]), a["name"])
        o.location.x = LIVE["off"]
        paint([o], {"color": a["color"], "rough": 0.35})
    bm.to_mesh(o.data)
    bm.free()
    LIVE["spikes"] = o.name
    pick([o])
    return {"name": o.name}


def live_near(a):
    """The place on the body nearest to a point."""
    p = surface(LIVE["rig"])[0].find_nearest(Vector(a["point"]))[0]
    return {"at": [p.x + LIVE["off"], p.y, p.z] if p else a["point"]}


def live_aim(a):
    """The object just added by hand: where it has to go, how big, how turned. Nothing changes yet."""
    o = bpy.context.view_layer.objects.active
    before = (o.location.copy(), o.rotation_euler.copy(), o.scale.copy())
    place(o, a["add"])
    if not any(k in a["add"] for k in ("at", "on", "by")):
        free_place(o)
    out = {"at": list(o.location), "turn": [math.degrees(x) for x in o.rotation_euler], "size": list(o.scale)}
    o.location, o.rotation_euler, o.scale = before
    return out


def live_settle(a):
    """What was done by hand is made exact, and painted."""
    o, add = bpy.context.view_layer.objects.active, a["add"]
    turn = Euler([math.radians(d) for d in a["turn"]])
    right = (o.location - Vector(a["at"])).length < 0.02 and (o.scale - Vector(a["size"])).length < 0.02 and \
        o.rotation_euler.to_quaternion().rotation_difference(turn.to_quaternion()).angle < 0.02
    o.location, o.rotation_mode, o.rotation_euler, o.scale = a["at"], "XYZ", turn, a["size"]
    o.name = add.get("name") or add["shape"].capitalize()
    o["ultron_shape"] = add["shape"]
    if add["shape"] in ("sphere", "ball", "torus") or add.get("smooth"):
        for p in o.data.polygons:
            p.use_smooth = True
    if any(k in add for k in ("color", "metal", "rough", "glow", "glass")):
        paint([o], add)
    pick([o])
    bpy.ops.ed.undo_push(message="Ultron")
    return {"right": right, "name": o.name}


def live_drop(a):
    """What a wrong key added goes away."""
    o = bpy.context.scene.objects.get(a["name"])
    if o:
        bpy.data.objects.remove(o, do_unlink=True)


def live_gather(a):
    """The parts become one model."""
    if bpy.context.mode != "OBJECT" and bpy.context.view_layer.objects.active:
        bpy.ops.object.mode_set(mode="OBJECT")
    parts = [bpy.context.scene.objects[n] for n in a["parts"] if n in bpy.context.scene.objects]
    if not parts:
        return {}
    top = put_in(None, a["name"])
    top.empty_display_size = 0.2
    top["ultron_shape"] = a["name"].lower()
    top.location.x = LIVE["off"]
    for o in parts:
        o.parent = top
        o.location.x -= LIVE["off"]
    if "scale" in a:
        top.scale = [a["scale"]] * 3
    place(top, a)
    if not any(k in a for k in ("at", "on", "by")):
        free_place(top)
    pick([top])
    bpy.ops.ed.undo_push(message="Ultron")
    return {"name": top.name}


def turning():
    """The owner looks at it from all sides."""
    t = (time.time() - LIVE["turn"]) / 7
    try:
        v = view3d()[1].spaces.active.region_3d
        now = 2 * math.pi * min(1, t) ** 2 * (3 - 2 * min(1, t))
        v.view_rotation = Euler((0, 0, now - LIVE["turned"])).to_quaternion() @ v.view_rotation
        LIVE["turned"] = now
    except Exception:
        return None
    return 0.03 if t < 1 else None


def live_end(a):
    if LIVE["draw"]:
        bpy.types.SpaceView3D.draw_handler_remove(LIVE["draw"], "WINDOW")
    LIVE.update(draw=None, keys="", text="", until=0.0, rig="", off=0.0)
    if bpy.context.mode != "OBJECT" and bpy.context.view_layer.objects.active:
        bpy.ops.object.mode_set(mode="OBJECT")
    _, area, _ = view3d()
    s = area.spaces.active
    s.shading.show_xray = False
    if a.get("show"):
        s.shading.type = "MATERIAL"
    if LIVE["extras"] is not None:
        s.overlay.show_extras, LIVE["extras"] = LIVE["extras"], None
    if a.get("turn"):
        lo, hi = box(find("last")[0])
        s.region_3d.view_location, s.region_3d.view_distance = (lo + hi) / 2, max((hi - lo).length * 1.3, 0.5)
        LIVE["turn"], LIVE["turned"] = time.time(), 0.0
        bpy.app.timers.register(turning, first_interval=0.4)


def live_xray(a):
    s = view3d()[1].spaces.active.shading
    right, s.show_xray = s.show_xray == a["on"], a["on"]
    return {"right": right}


LIVES = {"ready": live_ready, "words": words, "look": live_look, "rig": live_rig, "picked": live_picked, "dress": live_dress, "sheet": live_sheet, "spikes": live_spikes,
         "near": live_near, "aim": live_aim, "settle": live_settle, "drop": live_drop, "gather": live_gather, "xray": live_xray, "end": live_end}


def run_live(actions):
    """In the mode Blender is in, and without a step for undo: the keys pressed by hand make their own."""
    at, out = "", {}
    LIVE["until"] = time.time() + 4
    try:
        with window():
            for a in actions:
                at = a["op"]
                out.update(LIVES[at](a) or {})
                bpy.context.view_layer.update()
        return {"ok": True, "live": out}
    except Exception as e:
        if not isinstance(e, Problem):
            traceback.print_exc()
        return {"ok": False, "error": "%s: %s" % (at, str(e).strip()[:300])}


def run(actions):
    if actions and all(a["do"] == "live" for a in actions):
        return run_live(actions)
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
    return 0.04 if time.time() < LIVE["until"] else 0.2


if bpy.app.background:  # tests: no window, one job after another until "quit" appears
    while not os.path.exists(os.path.join(DIR, "quit")):
        tick()
        time.sleep(0.05)
else:
    bpy.app.timers.register(tick, first_interval=0.5, persistent=True)
