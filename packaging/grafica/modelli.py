# Modellini 3D dei dispositivi: disegnati qui e resi con Blender (Cycles).
#   pip install bpy pillow numpy
#   python packaging/grafica/modelli.py giro [nome…]     fermo + giro → crates/lanusb/gui/m3
#   python packaging/grafica/modelli.py ritaglia         toglie il vuoto attorno (dopo giro)
#   python packaging/grafica/modelli.py prova [nome…]    solo il fermo, veloce → target/grafica/m3
# I file ottenuti sono già nel repository.
import bpy, sys, os, math
from mathutils import Vector, Matrix
import numpy as np
from PIL import Image
SOFT = 2.2      # quanto sono tondi gli spigoli

def hexc(h):
    v = [int(h[i:i+2], 16) / 255 for i in (1, 3, 5)]
    return [x / 12.92 if x <= .04045 else ((x + .055) / 1.055) ** 2.4 for x in v] + [1]
MATS = {}
COLORI = {'fume': '#5d6785', 'notte': '#27358f', 'corallo': '#ff7a5c', 'simbolo': '#ffffff', 'viola': '#8a5cf6', 'arancio': '#ff9a3d', 'legno': '#e3b27a', 'menta': '#2fc6a4', 'nero': '#2f3a52', 'antracite': '#46557a', 'grigio': '#8fa0c4', 'bianco': '#f4f7ff', 'panna': '#d5dff5', 'acciaio': '#c9d6f2', 'cromo': '#dfe8fb', 'blu': '#1677ff', 'azzurro': '#5cb8ff', 'rosso': '#ff5a4f', 'verde': '#2fd17c', 'ledblu': '#5cc2ff', 'gomma': '#27314a', 'lente': '#123a86', 'vetro': '#1c2b52', 'carta': '#ffffff', 'oro': '#ffc14d', 'schermo': '#3f9bff'}
LUCE = {'verde': 2.5, 'ledblu': 5, 'schermo': .5, 'simbolo': .35}
def mat(n):
    if n in MATS: return MATS[n]
    m = bpy.data.materials.new(n); m.use_nodes = True
    b = next(x for x in m.node_tree.nodes if x.type == 'BSDF_PRINCIPLED')
    b.inputs['Base Color'].default_value = hexc(COLORI[n]); b.inputs['Roughness'].default_value = .48
    b.inputs['Coat Weight'].default_value = .12; b.inputs['Coat Roughness'].default_value = .05
    b.inputs['Subsurface Weight'].default_value = .12; b.inputs['Subsurface Radius'].default_value = (.4, .4, .5)
    if n in LUCE: b.inputs['Emission Color'].default_value = hexc(COLORI[n]); b.inputs['Emission Strength'].default_value = LUCE[n]
    MATS[n] = m; return m
def finish(o, m, r, seg=6):
    o.data.materials.append(mat(m))
    for p in o.data.polygons: p.use_smooth = True
    if r:
        b = o.modifiers.new('b', 'BEVEL'); b.width = r; b.segments = seg; b.limit_method = 'ANGLE'; b.angle_limit = math.radians(40); b.harden_normals = True
    return o
# x a destra, y verso il fondo (davanti = -y), z in alto; base in z.
def box(x, y, z, w, d, h, m, r=.25, rot=None):
    bpy.ops.mesh.primitive_cube_add(size=1, location=(x, y, z + h / 2)); o = bpy.context.object
    o.scale = (w, d, h); bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    if rot: o.rotation_euler = rot
    return finish(o, m, min(r * SOFT, .48 * min(w, d, h)))
def cyl(x, y, z, r, L, m, ax='z', bev=.08, r2=None):
    if r2 is None: bpy.ops.mesh.primitive_cylinder_add(radius=r, depth=L, vertices=96, location=(x, y, z))
    else: bpy.ops.mesh.primitive_cone_add(radius1=r, radius2=r2, depth=L, vertices=96, location=(x, y, z))
    o = bpy.context.object
    if ax == 'y': o.rotation_euler = (math.pi / 2, 0, 0)
    if ax == 'x': o.rotation_euler = (0, math.pi / 2, 0)
    return finish(o, m, min(bev * (1 + (SOFT - 1) * .5), .45 * L, .45 * r))
def slab(x, y, z, w, d, h, corner, m, edge=.15):      # scatola con angoli tondi in pianta
    o = box(x, y, z, w, d, h, m, 0); o.modifiers.clear()
    import bmesh
    bm = bmesh.new(); bm.from_mesh(o.data)
    e = [e for e in bm.edges if abs((e.verts[0].co - e.verts[1].co).z) > .5 * h]
    bmesh.ops.bevel(bm, geom=e, offset=corner, segments=16, affect='EDGES', profile=.5); bm.to_mesh(o.data); bm.free()
    for p in o.data.polygons: p.use_smooth = True
    b = o.modifiers.new('b', 'BEVEL'); b.width = min(edge * SOFT, .48 * h); b.segments = 6; b.limit_method = 'ANGLE'; b.angle_limit = math.radians(50); b.harden_normals = True
    return o
def ball(x, y, z, r, m, s=(1, 1, 1)):
    bpy.ops.mesh.primitive_uv_sphere_add(radius=r, segments=96, ring_count=48, location=(x, y, z)); o = bpy.context.object; o.scale = s
    return finish(o, m, 0)
def ring(x, y, z, r, t, m, rot=(0, 0, 0)):
    bpy.ops.mesh.primitive_torus_add(major_radius=r, minor_radius=t, major_segments=96, minor_segments=24, location=(x, y, z), rotation=rot); return finish(bpy.context.object, m, 0)
def tube(pts, t, m, smooth=False, closed=False):
    if not smooth:
        out = []
        for a, b in zip(pts, pts[1:]):
            a, b = Vector(a), Vector(b); bpy.ops.mesh.primitive_cylinder_add(radius=t, depth=(b - a).length, vertices=48, location=(a + b) / 2)
            o = bpy.context.object; o.rotation_euler = (b - a).to_track_quat('Z', 'Y').to_euler(); finish(o, m, 0)
            out.append(o)
        return out + [ball(*q, t, m) for q in pts]
    c = bpy.data.curves.new('t', 'CURVE'); c.dimensions = '3D'; c.bevel_depth = t; c.bevel_resolution = 8; c.use_fill_caps = True
    s = c.splines.new('NURBS' if smooth else 'POLY'); s.points.add(len(pts) - 1)
    for p, q in zip(s.points, pts): p.co = (*q, 1)
    if smooth: s.use_endpoint_u = True; s.order_u = 4
    s.use_cyclic_u = closed; c.resolution_u = 24
    o = bpy.data.objects.new('t', c); bpy.context.collection.objects.link(o); c.materials.append(mat(m))
    return o
def arc(cx, y, cz, r, a0, a1, t, m):
    n = 40; tube([(cx + r * math.cos(math.radians(a0 + (a1 - a0) * i / n)), y, cz + r * math.sin(math.radians(a0 + (a1 - a0) * i / n))) for i in range(n + 1)], t, m, True)

def slab_f(x, y, z, w, h, d, corner, m, edge=.08):     # come slab, ma in piedi: faccia verso chi guarda, centrata in z
    o = slab(0, 0, 0, w, h, d, corner, m, edge); o.data.transform(Matrix.Rotation(math.pi / 2, 4, 'X')); o.location = (x, y, z); return o
def cut_below(z):                                         # base piatta
    import bmesh
    o = bpy.context.object; bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    bm = bmesh.new(); bm.from_mesh(o.data); bmesh.ops.bisect_plane(bm, geom=bm.verts[:] + bm.edges[:] + bm.faces[:], plane_co=(0, 0, z), plane_no=(0, 0, 1), clear_inner=True); bm.to_mesh(o.data); bm.free()

def photo_printer():
    box(0, 0, .25, 9, 9.4, 8.7, 'nero', .5); [cyl(sx * 3.2, sy * 3.2, .15, .5, .3, 'gomma') for sx in (-1, 1) for sy in (-1, 1)]
    slab(0, .1, 8.85, 7, 7.4, .3, 1.2, 'antracite', .1)
    slab_f(0, -4.72, 6.6, 7.2, 3.2, .3, .8, 'antracite'); slab_f(0, -4.72, 2.7, 7.2, 3.4, .3, .8, 'antracite')
    slab_f(0, -4.9, 2.9, 6.2, .9, .16, .4, 'gomma')
    slab(0, -6.1, 2.35, 6.4, 3, .24, .6, 'grigio', .08)
    box(0, -6.05, 2.7, 5.4, 3.6, .05, 'carta', .02, (.06, 0, 0)); box(0, -6.05, 2.75, 4.8, 3, .05, 'azzurro', .02, (.06, 0, 0)); ball(-1.2, -6.2, 2.84, .55, 'oro', (1, 1, .06))
    slab_f(1.9, -4.9, 7.1, 1.9, .7, .12, .3, 'vetro'); ball(-2.4, -4.88, 7.1, .24, 'verde', (1, .5, 1))
def foto(x, w, profilo):                                  # stampa con un tramonto disegnato, che esce curva: profilo = punti (y, z)
    P = [Vector((0, *q)) for q in profilo]; F = []          # curva morbida fra i punti
    for i in range(len(P) - 1):
        p0, p1, p2, p3 = P[max(i - 1, 0)], P[i], P[i + 1], P[min(i + 2, len(P) - 1)]
        F += [.5 * (2 * p1 + (p2 - p0) * t + (2 * p0 - 5 * p1 + 4 * p2 - p3) * t ** 2 + (3 * p1 - p0 - 3 * p2 + p3) * t ** 3) for t in (k / 8 for k in range(8))]
    F.append(P[-1]); n = len(F) - 1
    def foglio(x0, x1, i0, i1, su, m):
        vs = []
        for i in range(i0, i1 + 1):
            d = (F[min(i + 1, n)] - F[max(i - 1, 0)]).normalized(); q = F[i] + Vector((0, d.z, -d.y)) * su
            vs += [(x + x0, q.y, q.z), (x + x1, q.y, q.z)]
        me = bpy.data.meshes.new('f'); me.from_pydata(vs, [], [(2 * i, 2 * i + 1, 2 * i + 3, 2 * i + 2) for i in range(i1 - i0)]); o = bpy.data.objects.new('f', me); bpy.context.collection.objects.link(o)
        finish(o, m, 0); so = o.modifiers.new('s', 'SOLIDIFY'); so.thickness = .05; so.offset = 0
    v = w / 2; foglio(-v, v, 0, n, 0, 'carta'); q = lambda f: round(1 + f * (n - 2))
    for f0, f1, m in ((0, .22, 'notte'), (.22, .4, 'viola'), (.4, .54, 'corallo'), (.54, .62, 'oro'), (.62, 1, 'azzurro')): foglio(-v * .92, v * .92, q(f0), q(f1), .05, m)
    for k, f in enumerate((.68, .77, .86)): foglio(-v * (.42 - k * .1), v * (.42 - k * .1), q(f), q(f) + 1, .1, 'oro')
def dnp():                                                # DNP DS620 / DS820: bassa e profonda, sportello nero lucido
    box(0, .3, .15, 10.6, 12.6, 6, 'bianco', .22); slab(0, .5, 6.05, 9.4, 11, .16, .9, 'panna', .05)
    slab_f(0, -6.05, 4.75, 7.2, .5, .2, .14, 'gomma'); foto(.3, 6, [(-5.6, 4.86), (-6.6, 4.8), (-7.8, 4.45), (-8.9, 3.75), (-9.7, 2.8)])
    slab_f(.35, -6.12, 2.75, 8.2, 2.9, .34, .4, 'vetro', .06); slab_f(.35, -6.31, 3.95, 7.4, .12, .05, .05, 'grigio', .01)
    slab_f(.2, -6.08, .72, 4.2, .66, .3, .2, 'antracite'); slab_f(.2, -6.26, .78, 3.4, .28, .16, .1, 'grigio', .03)
    [ball(-4.55, -6.06, 3.7 - i * .5, .13, m, (1, .6, 1)) for i, m in enumerate(('verde', 'ledblu', 'grigio', 'grigio'))]; slab_f(4.6, -6.08, .75, .75, .5, .2, .1, 'gomma', .03); slab_f(0, -6.03, 5.55, 1.5, .28, .06, .1, 'blu', .02)
    [box(-5.3, 2.2 + i * .55, 2.2, .1, .26, 2.4, 'grigio', .04) for i in range(6)]; [box(5.3, 2.2 + i * .55, 2.2, .1, .26, 2.4, 'grigio', .04) for i in range(6)]; [cyl(sx * 4.4, sy * 5.2 + .3, .1, .5, .25, 'gomma') for sx in (-1, 1) for sy in (-1, 1)]
def surelab():                                            # Epson SureLab D700 / D800
    L, H = 11.6, 9
    for sx in (-1, 1): box(sx * 4.6, .4, .2, 2.4, 10.4, 5, 'panna', .12); box(sx * 4.6, .4, 5.25, 2.4, 10.4, 2.5, 'bianco', .1)
    box(0, 1.6, .2, 6.9, 8, 7.5, 'bianco', .1); box(0, -3.6, 6.45, 6.9, 2.4, 1.3, 'bianco', .06)
    # coperchio in tre pezzi, un po' piu' stretto in alto
    for x, w in ((-4.55, 2.5), (0, 6.5), (4.55, 2.5)): box(x, .5, 7.8, w, 10, 1.2, 'bianco' if x else 'panna', .2)
    box(0, -4.3, 8.5, 2.5, .5, .3, 'bianco', .06)
    # apertura: cornice nera, sportello fume', fondo scuro, barra bianca sotto la feritoia
    slab_f(0, -4.35, 3.35, 6.75, 6.2, .5, .12, 'gomma', .03); slab_f(0, -4.62, 3.5, 6.2, 4.1, .16, .16, 'fume', .03); slab_f(0, -4.66, .85, 6.75, 1.25, .36, .1, 'nero', .03)
    slab_f(0, -4.7, 6.02, 6.5, .75, .5, .18, 'cromo', .05); slab_f(0, -4.98, 5.75, 2.5, .34, .12, .08, 'antracite', .03)
    foto(0, 4.7, [(-4.3, 6.55), (-5.2, 6.5), (-6.3, 6), (-7.1, 5), (-7.6, 3.7), (-7.8, 2.6)])
    for sx in (-1, 1):
        slab_f(sx * 4.6, -4.84, 6.4, 1.75, .2, .08, .08, 'grigio', .02); [ball(sx * 4.6 + (i - 1) * .55, -4.9, 6.4, .085, m, (1, .5, 1)) for i, m in enumerate(('oro', 'azzurro', 'ledblu') if sx < 0 else ('corallo', 'nero', 'rosso'))]
        slab_f(sx * 4.6, -4.82, 5.35, 1.7, .5, .12, .12, 'grigio', .03)
    slab_f(-5.05, -4.86, 7.05, .5, .5, .1, .1, 'antracite', .03); slab_f(-4.15, -4.86, 7.05, .72, .5, .1, .1, 'panna', .03); slab_f(-4.6, -4.86, 7.55, 1.75, .14, .06, .06, 'ledblu', .02)
    slab_f(4.6, -4.84, 7.1, 1.4, .3, .05, .08, 'panna', .02); slab_f(0, -4.84, 7.15, 1.5, .3, .05, .08, 'antracite', .02)
    [box(-5.82, 2.6, 5.6 + i * .3, .08, 1.6, .14, 'grigio', .02) for i in range(5)]; [box(5.82, 2.6, 5.6 + i * .3, .08, 1.6, .14, 'grigio', .02) for i in range(5)]
    [cyl(sx * 4.6, sy * 4 + .4, .12, .5, .26, 'gomma') for sx in (-1, 1) for sy in (-1, 1)]
def lab_printer():                                        # minilab a getto
    box(0, .2, .2, 14.4, 8.6, 8, 'bianco', .5); slab(0, .4, 8.1, 12.4, 6.6, .4, 1.4, 'panna', .12)
    slab_f(-1.5, -4.15, 3, 9.2, 3.4, .3, .7, 'nero'); slab(-1.5, -5.4, 1.5, 8, 3.4, .28, .8, 'antracite', .08)
    box(-1.5, -5.3, 1.85, 6.2, 3.4, .05, 'carta', .02); box(-1.5, -5.3, 1.9, 5.5, 2.8, .05, 'arancio', .02); ball(.2, -5.6, 1.98, .7, 'oro', (1, 1, .05))
    slab_f(5.1, -4.2, 6.2, 2.9, 1.9, .3, .5, 'vetro'); slab_f(5.1, -4.36, 6.2, 2.4, 1.4, .1, .35, 'schermo'); slab_f(5.1, -4.2, 2.8, 2.6, 3, .2, .5, 'panna'); ball(-5.6, -4.12, 6.6, .24, 'verde', (1, .5, 1)); slab_f(-1.5, -4.15, 6.4, 6, .5, .12, .2, 'azzurro')
def printer():
    box(0, 0, .2, 11.4, 8.4, 5, 'bianco', .5); slab(0, .5, 5.1, 10, 6, .5, 1.4, 'antracite', .16)
    box(0, 3.4, 5.2, 7.4, .5, 4.4, 'panna', .2, (-.28, 0, 0)); box(0, 3.1, 5.6, 6.4, .06, 5, 'carta', .02, (-.28, 0, 0))
    slab_f(0, -4.1, 2.3, 8, 2, .3, .6, 'nero'); slab(0, -5.6, 1.4, 7, 3.6, .26, .8, 'grigio', .08); box(0, -5.6, 1.72, 5.8, 3.6, .05, 'carta', .02); [box(-.6, -6.6 + i * .7, 1.77, 3.6, .22, .03, 'azzurro', .01) for i in range(3)]
    slab_f(3.7, -4.15, 4.3, 2.4, .9, .16, .4, 'schermo'); ball(-4.3, -4.12, 4.3, .24, 'verde', (1, .5, 1))
def scanner():
    box(0, 0, .3, 11, 14.6, 2.6, 'antracite', .5); box(0, .1, 2.8, 10, 13.6, .3, 'azzurro', .06); box(0, .1, 3.15, 11, 14.6, 2, 'nero', .45)
    slab(0, .1, 5.08, 8.4, 11.4, .22, 1.4, 'antracite', .08); slab(0, .4, 5.26, 5, 6.4, .1, .9, 'nero', .03)
    [cyl(-3.6 + i * 1.15, -7.35, 1.6, .38, .3, 'panna' if i else 'verde', 'y', .06) for i in range(4)]; slab_f(2.9, -7.35, 1.6, 2, .6, .14, .28, 'cromo'); [box(sx * 3.4, 7.2, 2.2, 1.3, .7, 2, 'grigio', .15) for sx in (-1, 1)]
def webcam():
    slab(0, .6, 0, 6, 4.6, .55, 1.6, 'nero', .12); cyl(0, .8, 1.7, .5, 2.6, 'acciaio'); ball(0, .8, 3, .75, 'antracite')
    slab_f(0, 0, 5.2, 11.4, 4.2, 2.9, 2, 'nero', .3); slab_f(0, -1.42, 5.2, 10, 3.1, .2, 1.5, 'vetro')
    cyl(0, -1.75, 5.2, 1.62, .5, 'cromo', 'y', .12); cyl(0, -1.95, 5.2, 1.34, .3, 'gomma', 'y', .06); ball(0, -1.95, 5.2, 1.08, 'lente', (1, .35, 1)); ball(-.35, -2.28, 5.6, .24, 'cromo', (1, .4, 1))
    ball(3.6, -1.56, 5.2, .24, 'verde', (1, .5, 1)); [cyl(-4 + i * .5, -1.54, 5.2, .15, .1, 'grigio', 'y', .02) for i in range(4)]
def medical_camera():                                     # telecamera a manipolo (Futudent)
    slab(0, 1, 0, 6, 6, .6, 2.4, 'nero', .12); cyl(0, 1.4, 2, .6, 3, 'acciaio'); ball(0, 1.4, 3.6, .9, 'antracite')
    cyl(0, 1.6, 5.4, 1.9, 9, 'bianco', 'y', .7); cyl(0, -3.4, 5.4, 2.5, 2, 'panna', 'y', .5); cyl(0, -4.5, 5.4, 2.05, .3, 'gomma', 'y', .06); ball(0, -4.45, 5.4, 1.5, 'lente', (1, .35, 1)); ball(-.45, -4.9, 5.9, .32, 'cromo', (1, .4, 1))
    [ball(1.95 * math.cos(math.radians(k * 60)), -4.42, 5.4 + 1.95 * math.sin(math.radians(k * 60)), .2, 'ledblu', (1, .6, 1)) for k in range(6)]
    slab(0, .6, 7.2, 1.4, 2.6, .3, .6, 'blu', .1); tube([(0, 5.8, 5.4), (0, 7.6, 5.4), (.4, 8.2, 3), (1.6, 7, .4), (3.6, 6, .25)], .3, 'nero', True)
def still_camera():
    slab_f(0, 0, 3.7, 11.4, 7, 3.6, 1.4, 'nero', .3); slab_f(0, .1, 7.2, 4.4, 2.4, 3, .8, 'antracite', .3); slab_f(0, -1.75, 3.2, 10.2, 3.6, .2, .9, 'antracite')
    cyl(0, -2.6, 3.7, 2.8, 2, 'nero', 'y', .2); cyl(0, -3.9, 3.7, 2.6, 1.4, 'antracite', 'y', .2); ring(0, -4.4, 3.7, 2.35, .16, 'azzurro', (math.pi / 2, 0, 0)); cyl(0, -4.6, 3.7, 2.2, .3, 'gomma', 'y', .06); ball(0, -4.55, 3.7, 1.85, 'lente', (1, .35, 1)); ball(-.6, -5.1, 4.4, .4, 'cromo', (1, .4, 1))
    cyl(4, 0, 7.4, .85, .7, 'cromo'); cyl(-4, 0, 7.35, 1, .55, 'panna'); ball(-3.7, -1.9, 5.9, .4, 'rosso', (1, .5, 1)); slab_f(0, -1.5, 7.3, 1.8, .9, .3, .3, 'vetro')
def storage():
    slab(0, 1.2, 0, 4.4, 9.4, 1.7, 1.3, 'blu', .3); slab(0, 1.6, 1.6, 3, 6.4, .16, .9, 'azzurro', .05); cyl(0, 4.9, .85, .55, 1.9, 'cromo', 'z', .05)
    box(0, -5.2, .3, 3.1, 3.8, 1.15, 'acciaio', .06); [box(sx * .72, -5.6, 1.4, .62, .75, .08, 'gomma', .02) for sx in (-1, 1)]; box(0, -7.08, .55, 2.6, .12, .65, 'gomma', .02)
def disk():
    slab(0, 0, .2, 8.4, 12, 1.8, 1.6, 'nero', .3); slab(0, 0, 1.95, 6.8, 10.4, .14, 1.1, 'antracite', .04); slab(0, 2.4, 2.05, 3.4, 3.4, .1, 1, 'blu', .03); cyl(0, 2.4, 2.18, .9, .08, 'azzurro'); ball(2.8, -5.95, 1.1, .24, 'ledblu', (1, .5, 1)); box(-1, -6, .75, 1.8, .2, .6, 'gomma', .06)
def license_key():
    slab(0, 1.4, 0, 4.2, 7, 1.7, 1.4, 'viola', .3); box(0, -3.7, .3, 3, 3.6, 1.1, 'acciaio', .06); [box(sx * .7, -4.1, 1.36, .6, .7, .08, 'gomma', .02) for sx in (-1, 1)]
    ring(0, .9, 1.95, .62, .24, 'oro'); tube([(0, 1.5, 1.95), (0, 3.7, 1.95)], .22, 'oro'); tube([(0, 3.6, 1.95), (.7, 3.6, 1.95)], .2, 'oro'); tube([(0, 2.8, 1.95), (.55, 2.8, 1.95)], .2, 'oro'); ring(0, 5.6, .85, 1.1, .2, 'cromo', (0, math.pi / 2, 0))
def audio():
    box(0, 0, .2, 13, 7, 4.6, 'rosso', .4); slab_f(0, -3.5, 2.5, 12, 3.7, .3, .9, 'nero')
    for x in (-4.4, -1.7): cyl(x, -3.8, 2.5, 1.05, .5, 'cromo', 'y', .12); cyl(x, -4.06, 2.5, .68, .1, 'gomma', 'y', .03)
    for x, r in ((.9, .72), (3.9, 1.3)): cyl(x, -4.1, 2.5, r, 1, 'panna', 'y', .2); box(x, -4.64, 2.5 + r * .3, .16, .08, r * .55, 'blu', .02)
    ring(.9, -3.7, 2.5, 1.02, .1, 'verde', (math.pi / 2, 0, 0)); [cyl(sx * 4.8, sy * 2.2, .1, .5, .3, 'gomma') for sx in (-1, 1) for sy in (-1, 1)]
def microphone():
    cyl(0, 0, .45, 3.4, .8, 'nero', 'z', .3); cyl(0, 0, 2.4, .45, 3.6, 'acciaio'); cyl(0, 0, 5.6, 1.9, 3.4, 'nero', 'z', .5); ring(0, 0, 7.3, 1.86, .18, 'azzurro'); cyl(0, 0, 8.4, 1.8, 2, 'cromo', 'z', .1); ball(0, 0, 9.4, 1.8, 'cromo')
    [ring(0, 0, 7.8 + i * .5, 1.82, .06, 'grigio') for i in range(4)]; tube([(0, 0, 7.7), (0, 0, 11.1)], .1, 'grigio'); cyl(0, -1.9, 5.8, .5, .3, 'panna', 'y', .08); ball(0, -1.86, 4.7, .2, 'verde', (1, .5, 1))
def keyboard():
    slab(0, 0, .1, 17, 6.6, .9, 1, 'nero', .2)
    for r, z in enumerate((2.1, .7, -.7)): [box(-7 + i * 1.4, z, .95, 1.16, 1.16, .5, 'azzurro' if (r, i) in ((0, 0), (1, 10)) else 'bianco', .12) for i in range(11)]
    for x, w, m in ((-6.6, 2, 'panna'), (-4.4, 1.6, 'panna'), (0, 6.6, 'bianco'), (4.5, 1.6, 'panna'), (6.7, 2, 'panna')): box(x, -2.1, .95, w, 1.16, .5, m, .12)
def mouse():
    ball(0, 0, .1, 3.1, 'bianco', (1, 1.6, .95)); cut_below(0.1); slab(0, 0, 0, 5.4, 8.8, .3, 2.6, 'panna', .06); tube([(0, -4.6, 1.2), (0, -2.4, 2.63), (0, -.6, 3.02)], .07, 'grigio', True); cyl(0, -2.6, 2.5, .62, .5, 'blu', 'x', .15); tube([(0, -4.6, .6), (0, -5.8, .7), (.5, -6.5, .35), (1.6, -6.7, .22), (2.8, -6.2, .22)], .22, 'antracite', True)
def controller():
    slab(0, .2, 1.4, 11, 5.4, 2, 2.4, 'nero', .4)
    for sx in (-1, 1):
        o = ball(sx * 4.6, -2, 1.7, 1.7, 'nero', (1, 2, 1)); o.rotation_euler = (.25, 0, sx * .25)
        cyl(sx * 2.1, -1.2, 3.6, .95, .5, 'antracite'); ring(sx * 2.1, -1.2, 3.95, .8, .16, 'gomma'); cyl(sx * 2.1, -1.2, 3.92, .75, .12, 'grigio'); slab(sx * 4, 2.7, 2.2, 2.6, 1.1, 1.1, .5, 'antracite', .15)
    for (a, m) in ((0, 'rosso'), (90, 'oro'), (180, 'azzurro'), (270, 'verde')): ball(4.1 + .72 * math.cos(math.radians(a)), .9 + .72 * math.sin(math.radians(a)), 3.4, .36, m, (1, 1, .6))
    box(-4.1, .9, 3.3, 1.9, .62, .4, 'bianco', .08); box(-4.1, .9, 3.3, .62, 1.9, .4, 'bianco', .08); ball(0, .9, 3.4, .45, 'ledblu', (1, 1, .4))
def sim_rig():
    box(0, 2.6, 0, 8.4, 5.2, 5, 'nero', .5); cyl(0, -.5, 5, 1.1, 2.2, 'acciaio', 'y', .1)
    ring(0, -1.8, 5.4, 4.9, .68, 'nero', (math.pi / 2, 0, 0)); ring(0, -1.8, 5.4, 4.9, .7, 'nero', (math.pi / 2, 0, 0)); slab_f(0, -1.8, 5.2, 9.4, 1.5, .5, .6, 'antracite'); slab_f(0, -1.8, 3.2, 1.7, 4.4, .5, .6, 'antracite'); cyl(0, -2.1, 5.2, 1.7, .7, 'grigio', 'y', .2); cyl(0, -2.5, 5.2, 1.15, .3, 'rosso', 'y', .12)
    box(0, -2.45, 9.8, .9, .18, 1.1, 'oro', .04); [ball(sx * 2.7, -2.15, 5.5, .32, m, (1, .6, 1)) for sx, m in ((-1, 'azzurro'), (1, 'verde'))]
def vr():
    slab_f(0, -1.2, 4.2, 11, 5.8, 4, 2.2, 'bianco', .4); slab_f(0, -3.25, 4.2, 9.6, 4.6, .3, 1.8, 'vetro'); [ball(sx * 3.6, -3.4, 4.2 + dz, .42, 'azzurro', (1, .4, 1)) for sx in (-1, 1) for dz in (-1.3, 1.3)]
    pts = [(5.2 * math.cos(math.radians(a)), 1.2 + 5.6 * math.sin(math.radians(a)), 4.4) for a in range(0, 181, 12)]; tube([(5.2, -.6, 4.4)] + pts + [(-5.2, -.6, 4.4)], .62, 'antracite', True); tube([(0, -.4, 7), (0, 2, 8.6), (0, 5, 7.6), (0, 6.7, 4.8)], .5, 'antracite', True); slab_f(0, 6.7, 4.4, 4, 2.2, 1, .9, 'nero')
def printer3d():
    box(0, 0, 0, 11, 10, 1.7, 'nero', .3); slab_f(3.2, -5, .95, 2.4, .9, .16, .3, 'schermo'); [box(sx * 4.8, 1, 1.5, 1, 1, 10.2, 'acciaio', .15) for sx in (-1, 1)]; box(0, 1, 11.3, 11, 1.4, 1.1, 'nero', .25)
    slab(0, -.6, 1.9, 7.8, 7.6, .4, .8, 'antracite', .08); box(0, 1, 7.4, 9, .7, .8, 'cromo', .1); box(0, .1, 6.4, 2.4, 1.6, 2.4, 'antracite', .2); cyl(0, -.1, 6.1, .45, .8, 'oro', 'z', .05, .2)
    [ring(0, -.4, 2.5 + i * .34, 1.7 - abs(i - 3) * .12, .2, 'arancio') for i in range(9)]; cyl(0, -.4, 3.6, 1.5, 2.6, 'arancio'); cyl(3, 2.4, 12.6, 1.5, 1, 'arancio', 'y', .1); [cyl(3, 2.4 + k * .6, 12.6, 1.8, .16, 'panna', 'y', .04) for k in (-1, 1)]
def laser():
    box(0, 0, .2, 14, 10, 3.8, 'rosso', .4); slab(0, .4, 3.9, 12.2, 7.8, .3, 1, 'vetro', .06); box(-2, .4, 4.2, .8, 7.6, .5, 'cromo', .1); box(-2, -.4, 4.5, 1.8, 1.8, 1.1, 'nero', .15); ball(-2, -1.4, 5, .22, 'rosso'); slab(2.6, .2, 4.18, 4.4, 4.4, .16, .3, 'legno', .04); ring(2.6, .2, 4.36, 1.2, .08, 'nero'); slab_f(4.6, -5, 2.2, 3, 1.3, .16, .4, 'schermo'); ball(-5.4, -5, 2.2, .45, 'oro', (1, .6, 1))
def cnc():
    slab(0, 0, .2, 13.6, 10.6, 1.3, .8, 'grigio', .15); [box(sx * 5.8, .8, 1.3, 1.1, 2.6, 7, 'blu', .2) for sx in (-1, 1)]; box(0, 1, 6.6, 12.6, 1.6, 1.8, 'antracite', .2); box(0, -.2, 5, 2.6, 1.6, 4, 'cromo', .2); cyl(0, -1.2, 5.6, 1, 3.6, 'nero', 'z', .2); cyl(0, -1.2, 3.4, .28, 1.4, 'oro'); slab(0, -1.6, 1.4, 7, 5, .9, .3, 'legno', .06); ring(0, -1.4, 2.35, 1.4, .13, 'nero')
RUNE = [(-2.5, 2.5), (2.5, -2.5), (0, -5), (0, 5), (2.5, 2.5), (-2.5, -2.5)]
def bluetooth():
    slab_f(0, 0, 4.9, 9.6, 9.6, 2.6, 3, 'blu', .5); tube([(x * .6, -1.36, 4.9 + z * .6) for x, z in RUNE], .4, 'simbolo')
def network():
    slab(0, .4, .2, 9.6, 6.4, 1.7, 1.8, 'nero', .3); [cyl(sx * 3.4, 3, 5.2, .38, 7, 'antracite', 'z', .3) for sx in (-1, 1)]; [ball(sx * 3.4, 3, 1.9, .62, 'grigio') for sx in (-1, 1)]; [ball(-2 + i * 1, -2.76, 1.1, .2, m, (1, .6, 1)) for i, m in enumerate(('verde', 'ledblu', 'ledblu'))]
    ball(0, 1.4, 3.1, .55, 'azzurro'); [arc(0, 1.4, 3.1, r, 45, 135, .3, m) for r, m in ((1.7, 'azzurro'), (2.9, 'azzurro'), (4.1, 'blu'))]
def serial():
    slab(0, 0, .3, 11, 7.6, .6, .8, 'menta', .1); box(-3.8, 0, .8, 3, 3, 1.7, 'acciaio', .12); slab(.6, 0, .85, 3, 3, .5, .3, 'nero', .06); [box(.6 + sx * 1.8, -1.1 + k * .55, .85, .5, .24, .14, 'cromo', .03) for sx in (-1, 1) for k in range(5)]
    [cyl(4.2, -2.4 + i * 1.2, 1.1, .22, .6, 'oro') for i in range(5)]; ball(2.8, 2.6, 1, .3, 'rosso'); ball(1.7, 2.6, 1, .3, 'verde'); slab_f(-3.8, -1.55, 1.7, 1.9, 1, .1, .1, 'gomma')
def phone():
    slab_f(0, 0, 6, 6.2, 12, .9, 1.1, 'nero', .2); slab_f(0, -.46, 6, 5.5, 11.3, .08, .85, 'schermo', .02); slab_f(0, -.53, 11, 1.5, .36, .06, .18, 'gomma', .02)
    for i in range(3):
        for j in range(3): slab_f(-1.6 + i * 1.6, -.54, 4 + j * 1.7, 1.15, 1.15, .1, .32, ('bianco', 'verde', 'oro', 'azzurro', 'rosso', 'bianco', 'arancio', 'bianco', 'viola')[i * 3 + j], .03)
    slab_f(0, -.53, 1.1, 2, .2, .06, .1, 'bianco', .02)
def other():                                              # cubo con presa USB
    box(0, 0, .2, 8.6, 8.6, 5.6, 'bianco', .6); slab(0, 0, 5.75, 6.4, 6.4, .2, 1.6, 'panna', .06); slab_f(0, -4.3, 3, 4.4, 2, .3, .5, 'acciaio'); slab_f(0, -4.45, 3, 3.6, 1.3, .16, .2, 'gomma'); box(0, -4.6, 3, 3, .2, .4, 'blu', .06); ball(2.9, -4.24, 4.7, .24, 'verde', (1, .5, 1))
    tube([(0, 1.6, 6.05), (0, -1.6, 6.05)], .2, 'blu'); tube([(0, -.8, 6.05), (1.1, .1, 6.05), (1.1, .9, 6.05)], .17, 'blu'); tube([(0, -.3, 6.05), (-1.1, .5, 6.05), (-1.1, 1, 6.05)], .17, 'blu'); cyl(0, -1.9, 6.05, .5, .3, 'blu'); box(1.1, 1.1, 5.95, .6, .6, .25, 'blu', .05); ball(-1.1, 1.2, 6.05, .34, 'blu', (1, 1, .5)); cyl(0, 1.9, 6.05, .5, .3, 'blu', 'z', .05)
def laptop():
    slab(0, 0, .1, 13, 8.8, .7, 1, 'bianco', .12); slab(0, 1, .78, 11.4, 4.6, .06, .5, 'panna', .02); [box(-5 + i * 1.12, 2.6 - r * 1.05, .8, .94, .86, .2, 'antracite', .05) for i in range(10) for r in range(4)]; slab(0, -2.8, .78, 4, 2, .06, .4, 'panna', .02)
    e = bpy.data.objects.new('e', None); bpy.context.collection.objects.link(e); e.location = (0, 4.3, .7); e.rotation_euler = (-.3, 0, 0)
    for o in (slab_f(0, 0, 4.3, 13, 8.6, .5, .9, 'bianco', .12), slab_f(0, -.24, 4.3, 12.1, 7.7, .1, .6, 'schermo', .02), *tube([(0, -.4, 2), (0, -.4, 6.2)], .22, 'simbolo'), *tube([(0, -.4, 3.2), (1.3, -.4, 4.4), (1.3, -.4, 5.2)], .18, 'simbolo'), *tube([(0, -.4, 2.7), (-1.3, -.4, 3.9), (-1.3, -.4, 4.6)], .18, 'simbolo'), ball(0, -.4, 1.9, .55, 'simbolo', (1, .4, 1)), ball(0, -.4, 6.4, .42, 'simbolo', (1, .4, 1)), ball(1.3, -.4, 5.4, .38, 'simbolo', (1, .4, 1)), ball(-1.3, -.4, 4.8, .38, 'simbolo', (1, .4, 1))): o.parent = e
NOMI = 'dnp surelab photo_printer lab_printer printer scanner webcam medical_camera still_camera storage disk license_key audio microphone keyboard mouse controller sim_rig vr printer3d laser cnc bluetooth network serial phone other'.split()

YAW, PITCH, GIRO, LATO = -32, 24, 30, 256
def scena(nome):
    MATS.clear(); bpy.ops.wm.read_factory_settings(use_empty=True); sc = bpy.context.scene
    globals()[nome](); bpy.context.view_layer.update()
    dg = bpy.context.evaluated_depsgraph_get(); pts = []
    objs = list(sc.objects)
    for o in objs:
        if o.type == 'EMPTY': continue
        e = o.evaluated_get(dg); pts += [e.matrix_world @ Vector(c) for c in e.bound_box]
    lo = Vector([min(p[i] for p in pts) for i in range(3)]); hi = Vector([max(p[i] for p in pts) for i in range(3)]); mid = (lo + hi) / 2; R = (hi - lo).length / 2
    # Tutto gira attorno al centro: luci, ombra e camera restano ferme.
    asse = bpy.data.objects.new('asse', None); sc.collection.objects.link(asse); asse.location = (mid.x, mid.y, 0); bpy.context.view_layer.update()
    for o in objs:
        if not o.parent: o.parent = asse; o.matrix_parent_inverse = asse.matrix_world.inverted()
    bpy.ops.mesh.primitive_plane_add(size=R * 14, location=(mid.x, mid.y, lo.z)); bpy.context.object.is_shadow_catcher = True
    yaw, pitch = math.radians(YAW), math.radians(PITCH)
    d = Vector((math.sin(yaw) * math.cos(pitch), -math.cos(yaw) * math.cos(pitch), math.sin(pitch)))
    cam = bpy.data.objects.new('c', bpy.data.cameras.new('c')); sc.collection.objects.link(cam); sc.camera = cam; cam.data.lens = 85
    cam.location = mid + d * R * 5.1; cam.rotation_euler = (-d).to_track_quat('-Z', 'Y').to_euler()
    def area(dirv, dist, s, e, col=(1, 1, 1)):
        l = bpy.data.lights.new('l', 'AREA'); l.size = s * R; l.energy = e * R * R; l.color = col; o = bpy.data.objects.new('l', l); sc.collection.objects.link(o); v = Vector(dirv).normalized(); o.location = mid + v * dist * R; o.rotation_euler = (-v).to_track_quat('-Z', 'Y').to_euler()
    area((-.5, -.55, 1.3), 3.2, 2.4, 66); area((1.4, -.7, .55), 3.4, 2.2, 24, (.88, .94, 1)); area((.3, 1.4, .9), 3.4, 2, 38); area((-1.6, -.6, .3), 3.6, 1.6, 16)
    w = bpy.data.worlds.new('w'); sc.world = w; w.use_nodes = True; bg = next(n for n in w.node_tree.nodes if n.type == 'BACKGROUND'); bg.inputs[0].default_value = (.86, .92, 1, 1); bg.inputs[1].default_value = .45
    sc.render.engine = 'CYCLES'; sc.cycles.use_denoising = True; sc.cycles.max_bounces = 4; sc.render.film_transparent = True; sc.render.use_persistent_data = True
    sc.view_settings.view_transform = 'Standard'; sc.view_settings.exposure = -.15
    return sc, asse
def scatta(sc, dove, lato, campioni):
    sc.cycles.samples = campioni; sc.render.resolution_x = sc.render.resolution_y = lato; sc.render.filepath = dove; bpy.ops.render.render(write_still=True)
    a = np.array(Image.open(dove).convert('RGBA')).astype(float); al = a[..., 3] / 255       # ombra: solo quella sotto l'oggetto
    a[..., 3] = np.where(al < .995, np.clip((al - .3) / .7, 0, 1), 1) * 255; im = Image.fromarray(a.astype('uint8')); im.save(dove); return im

if __name__ == '__main__':
    qui = os.path.dirname(os.path.abspath(__file__)); radice = os.path.join(qui, '..', '..'); tmp = os.path.join(radice, 'target', 'grafica', 'm3'); os.makedirs(tmp, exist_ok=True)
    cosa, nomi = sys.argv[1], sys.argv[2:] or NOMI
    if cosa == 'ritaglia':
        # Lo stesso quadrato per tutti i fotogrammi: girando non si sposta.
        for n in nomi:
            f = os.path.join(radice, 'crates/lanusb/gui/m3', n); st = Image.open(f + '-giro.webp').convert('RGBA'); h = st.height; fermo = Image.open(f + '.webp').convert('RGBA')
            al = np.maximum.reduce([np.array(st.crop((i * h, 0, i * h + h, h)))[..., 3] for i in range(GIRO)] + [np.array(fermo)[..., 3]]) > 24
            ys, xs = np.where(al); c = h / 2; r = math.ceil(max(c - xs.min(), xs.max() + 1 - c, (ys.max() + 1 - ys.min()) / 2)) + 2; cy = round((ys.min() + ys.max() + 1) / 2)
            if 2 * r >= h - 6: continue
            out = Image.new('RGBA', (2 * r * GIRO, 2 * r)); q = (int(c) - r, cy - r, int(c) + r, cy + r)
            for i in range(GIRO): out.paste(st.crop((i * h, 0, i * h + h, h)).crop(q), (i * 2 * r, 0))
            fermo.crop(q).save(f + '.webp', quality=92, method=6); out.save(f + '-giro.webp', quality=74, method=6); print(n, h, '->', 2 * r)
        sys.exit()
    for n in nomi:
        sc, asse = scena(n)
        if cosa == 'prova': scatta(sc, f'{tmp}/{n}.png', 420, 12); continue
        if cosa == 'grande': scatta(sc, f'{tmp}/{n}-grande.png', 720, 48); continue
        # Fermo e giro completo (un fotogramma ogni 12 gradi) in una striscia.
        striscia = Image.new('RGBA', (LATO * GIRO, LATO))
        for i in range(GIRO):
            asse.rotation_euler = (0, 0, math.radians(i * 360 / GIRO)); im = scatta(sc, f'{tmp}/{n}-giro.png', LATO, 14); striscia.paste(im, (i * LATO, 0))
        asse.rotation_euler = (0, 0, 0); fermo = scatta(sc, f'{tmp}/{n}.png', LATO, 40); striscia.paste(fermo, (0, 0))
        out = os.path.join(radice, 'crates/lanusb/gui/m3'); os.makedirs(out, exist_ok=True)
        fermo.save(f'{out}/{n}.webp', quality=82, method=6); striscia.save(f'{out}/{n}-giro.webp', quality=62, method=6)
