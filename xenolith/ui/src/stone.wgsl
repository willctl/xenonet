// xyz = clock and eased pointer tilt. w = active state.
@group(0) @binding(0) var<uniform> motion: vec4<f32>;
struct Surface {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) point: vec3<f32>,
    @location(2) pigment: vec3<f32>,
    @location(3) crystal: f32,
};
fn turn(p: vec3<f32>, a: vec2<f32>) -> vec3<f32> {
    let s = sin(a);
    let c = cos(a);
    let u = vec3<f32>(p.x*c.x+p.z*s.x,p.y,p.z*c.x-p.x*s.x);
    return vec3<f32>(u.x, u.y*c.y-u.z*s.y, u.z*c.y+u.y*s.y);
}
@vertex fn vs(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>,
              @location(2) color: vec3<f32>, @location(3) part: f32) -> Surface {
    let t = motion.x;
    let lift = select(0., .018 + .032*sin(t*1.7) + .073*motion.w, part > 1.5);
    let a = vec2<f32>(.18*sin(t*.81)+motion.y, .11*cos(t*.63)+motion.z);
    let v = turn(p + vec3<f32>(lift*.48, lift, lift*.4), a);
    let ndc = (v.xy + vec2<f32>(0.,.023*sin(t*1.43))) * (.82 / (1.0 - v.z*.19));
    return Surface(vec4<f32>(ndc, .5-v.z*.42, 1.),turn(n,a),v,color,select(0.,1.,part==1.));
}
@fragment fn fs(f: Surface) -> @location(0) vec4<f32> {
    let t = motion.x;
    let n = normalize(f.normal);
    let key = normalize(vec3<f32>(-.56+.5*sin(t*.9), .75, .65));
    let light = .49+.66*max(dot(n,key),0.);
    let fresnel = pow(1.-abs(n.z),2.);
    let gleam = pow(max(dot(n,normalize(key+vec3<f32>(0.,0.,1.))),0.),30.);
    let scan = abs(f.point.y-.35*f.point.x-(fract(t*.19)*3.-1.5));
    let edge = 1.-smoothstep(.0,.045,scan);
    let pulse = .5+.5*sin(2.7*t+f.point.x*5.);
    let mint = vec3<f32>(.14,1.,.71);
    let fracture = 1.-smoothstep(.0,.028,abs(f.point.x-.62*f.point.y-.16));
    let lit = f.pigment * (light+f.crystal*(.42+.44*pulse)) +
        mint*(.28*f.crystal*fracture+.19*fresnel+.35*edge+.12*motion.w) + vec3<f32>(.62,.96,1.)*gleam*.62;
    return vec4<f32>(lit,1.);
}
