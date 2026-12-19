package main

import "math"

type V3 [3]float64

func (a V3) Add(b V3) V3      { return V3{a[0] + b[0], a[1] + b[1], a[2] + b[2]} }
func (a V3) Sub(b V3) V3      { return V3{a[0] - b[0], a[1] - b[1], a[2] - b[2]} }
func (a V3) Mul(s float64) V3 { return V3{a[0] * s, a[1] * s, a[2] * s} }
func (a V3) Dot(b V3) float64 { return a[0]*b[0] + a[1]*b[1] + a[2]*b[2] }
func (a V3) Len() float64     { return math.Sqrt(a.Dot(a)) }
func (a V3) Cross(b V3) V3 {
	return V3{a[1]*b[2] - a[2]*b[1], a[2]*b[0] - a[0]*b[2], a[0]*b[1] - a[1]*b[0]}
}
func (a V3) Norm() V3 {
	l := a.Len()
	if l < 1e-12 {
		return a
	}
	return a.Mul(1 / l)
}

type Orbit struct {
	Target V3
	Dist   float64
	Yaw    float64
	Pitch  float64
	Fov    float64
}

func (o Orbit) Eye() V3 {
	sy, cy := math.Sincos(o.Yaw * math.Pi / 180)
	sp, cp := math.Sincos(o.Pitch * math.Pi / 180)
	return o.Target.Add(V3{o.Dist * cp * sy, o.Dist * sp, o.Dist * cp * cy})
}

func (o Orbit) Pose() CamPose {
	return CamPose{Eye: o.Eye(), Target: o.Target, Fov: o.Fov}
}

func OrbitFrom(p CamPose) Orbit {
	eye, tgt := V3(p.Eye), V3(p.Target)
	d := eye.Sub(tgt)
	dist := d.Len()
	if dist < 1e-6 {
		dist = 1
	}
	pitch := math.Asin(math.Max(-1, math.Min(1, d[1]/dist))) * 180 / math.Pi
	yaw := math.Atan2(d[0], d[2]) * 180 / math.Pi
	fov := p.Fov
	if fov <= 0 {
		fov = 50
	}
	return Orbit{Target: tgt, Dist: dist, Yaw: yaw, Pitch: pitch, Fov: fov}
}

func (o *Orbit) Rotate(dx, dy float64) {
	o.Yaw -= dx * 0.4
	o.Pitch = math.Max(-89, math.Min(89, o.Pitch+dy*0.4))
}

func (o *Orbit) Pan(dx, dy, viewH float64) {
	r, u, _ := basis(o.Eye(), o.Target)
	scale := 2 * o.Dist * math.Tan(o.Fov*math.Pi/360) / math.Max(viewH, 1)
	o.Target = o.Target.Add(r.Mul(-dx * scale)).Add(u.Mul(dy * scale))
}

func (o *Orbit) Zoom(f float64) {
	o.Dist = math.Max(0.3, math.Min(2000, o.Dist*f))
}

func basis(eye, target V3) (V3, V3, V3) {
	f := target.Sub(eye).Norm()
	up := V3{0, 1, 0}
	if f.Cross(up).Len() < 1e-4 {
		if math.Abs(f[1]) > 0.9 {
			up = V3{0, 0, -math.Copysign(1, f[1])}
		}
	}
	r := f.Cross(up).Norm()
	u := r.Cross(f)
	return r, u, f
}

func Project(p CamPose, world V3, w, h float64) (x, y float64, ok bool) {
	eye := V3(p.Eye)
	r, u, f := basis(eye, V3(p.Target))
	v := world.Sub(eye)
	z := v.Dot(f)
	if z < 0.05 {
		return 0, 0, false
	}
	k := 1 / math.Tan(p.Fov*math.Pi/360)
	aspect := w / math.Max(h, 1)
	nx := k / aspect * v.Dot(r) / z
	ny := k * v.Dot(u) / z
	return (nx + 1) / 2 * w, (1 - ny) / 2 * h, true
}

func AxisDirs(p CamPose) [3][2]float64 {
	r, u, _ := basis(V3(p.Eye), V3(p.Target))
	var out [3][2]float64
	for i, a := range []V3{{1, 0, 0}, {0, 1, 0}, {0, 0, 1}} {
		out[i] = [2]float64{a.Dot(r), -a.Dot(u)}
	}
	return out
}
