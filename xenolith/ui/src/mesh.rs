//! Facet rings in the coordinate system of the 256px mark. Each ring
//! connects to its own crown and pavilion, with an independently moving cap.
type Point = [f32; 3];
fn point([x, y, z]: Point) -> Point {
    [(x - 128.) / 128., (128. - y) / 128., z / 128.]
}
fn face(out: &mut Vec<f32>, a: Point, b: Point, c: Point, color: u32, part: f32) {
    let [a, b, c] = [a, b, c].map(point);
    let [x, y, z] = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let [u, v, w] = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let mut normal = [y * w - z * v, z * u - x * w, x * v - y * u];
    if normal[2] < 0. {
        normal = normal.map(|n| -n);
    }
    for p in [a, b, c] {
        out.extend_from_slice(&p);
        out.extend_from_slice(&normal);
        out.extend([16, 8, 0].map(|k| ((color >> k) & 255u32) as f32 / 255.));
        out.push(part);
    }
}
fn cut(out: &mut Vec<f32>, rim: &[Point], peak: Point, colors: &[u32], part: f32) {
    let back = [peak[0], peak[1], peak[2] - 88.];
    for i in 0..rim.len() {
        let (a, b) = (rim[i], rim[(i + 1) % rim.len()]);
        face(out, a, b, peak, colors[i % colors.len()], part);
        face(out, b, a, back, 0x0b383d, part);
    }
}
pub fn stone() -> Vec<f32> {
    let mut v = Vec::new();
    let left = [[14., 142., 0.], [39., 72., 9.], [103., 25., 0.], [143., 28., 7.], [111., 90., 25.], [102., 173., 23.], [123., 241., 0.], [52., 211., 5.]];
    cut(&mut v, &left, [68., 139., 64.], &[0x2bc38b, 0x9dffdb, 0xb2ffdc, 0x17a576, 0x135f51, 0x0a383b, 0x10494a, 0x146c57], 0.);
    let right = [[123., 241., 0.], [102., 173., 23.], [154., 161., 28.], [232., 105., 1.], [235., 154., 6.], [202., 207., 12.]];
    cut(&mut v, &right, [165., 179., 55.], &[0x103d42, 0x36ff9d, 0x43f9af, 0x87ffce, 0x2ec389, 0x19725f], 0.);
    face(&mut v, left[4], left[5], right[2], 0x061423, 0.);
    face(&mut v, left[4], right[2], [199., 97., -18.], 0x0a2b30, 0.);
    cut(
        &mut v,
        &[[103., 168., 36.], [129., 101., 40.], [145., 132., 35.], [187., 115., 28.], [155., 149., 39.]],
        [132., 147., 64.],
        &[0x25f19a, 0x149887, 0x2ac292, 0x4dffb1, 0x6affe1],
        1.,
    );
    cut(&mut v, &[[125., 150., 50.], [151., 91., 36.], [178., 84., 29.], [168., 114., 42.]], [148., 124., 65.], &[0x82fff6, 0xa3f8ff, 0x22cafd, 0x149aaf], 1.);
    cut(
        &mut v,
        &[[155., 50., 28.], [172., 13., 13.], [215., 35., 12.], [240., 75., 5.], [210., 94., 12.], [186., 76., 26.]],
        [193., 49., 51.],
        &[0x9effd6, 0xa1ffdc, 0x21836a, 0x0a4447, 0x105351, 0x4bd9fd],
        2.,
    );
    v
}
