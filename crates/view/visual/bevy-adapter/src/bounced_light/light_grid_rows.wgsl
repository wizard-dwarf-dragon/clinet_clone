#define_import_path benilla::light_grid_rows

// The light grid as it lies in memory. The game's shaders import it; the adapter's ray passes have it put
// in front of their text, without the lines that begin with #.

const PLACES: i32 = 6912;
const BOXES: i32 = 3;

struct Passing {
    // The mean light, and its lean along x, y and z. In the first w, the inflow it was found under; in the
    // second, how much in doubt it still is; in the third, the share of its rays that meet backs; in the
    // fourth, the share that meet nothing: the sky.
    light: array<vec4<f32>, 4>,
}

struct LightGrid {
    light: array<Passing, 20736>,
    // Which cell a row holds; w 0 nothing yet, 1 a place in the open, 2 one inside something, 3 one in the open
    // that is new, and still finding its light.
    cells: array<vec4<i32>, 20736>,
    // 64 directions a place: the mean distance seen, and the mean of its square.
    sight: array<array<u32, 64>, 20736>,
}
