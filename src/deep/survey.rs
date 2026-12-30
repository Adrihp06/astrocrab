//! Optional observing controls shared between single frames and coadds.
use super::{Options, background::Grid};
use crate::compare::fitsout::{self, Card, Data, Hdu, text};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(clap::Args, Default)]
pub(super) struct Extra {
    /// Add another independently timed exposure or directory. Repeat for more
    #[arg(long, value_name = "FITS")]
    pub add: Vec<String>,
    /// Save a joint, sky-subtracted image with count and split images on the first eligible grid
    #[arg(long, value_name = "NEW.fits")]
    pub coadd: Option<PathBuf>,
    /// Combine local sky solutions at the requested mesh, twice and four times that spacing
    #[arg(long, conflicts_with = "sky_level")]
    pub multiscale_sky: bool,
    /// Save the final fitted sky and noise planes
    #[arg(long, value_name = "NEW.fits")]
    pub sky_map: Option<PathBuf>,
    /// Fit circular light profiles for measured stars in a CSV with x,y,core,radius in FITS pixels
    #[arg(long, value_name = "STARS.csv")]
    pub halo_stars: Option<String>,
    /// Save the fitted light removed around explicit stars
    #[arg(long, requires = "halo_stars", value_name = "NEW.fits")]
    pub halo_model: Option<PathBuf>,
    /// Search for elongated ridges with parallel background strips and both signs
    #[arg(long)]
    pub streams: bool,
    /// Odd width in pixels of the central strip. Length is seven widths. Default 5
    #[arg(long, requires = "streams", value_name = "PIXELS")]
    pub stream_width: Option<usize>,
    /// Save the strongest signed ridge score at each tested centre
    #[arg(long, requires = "streams", value_name = "NEW.fits")]
    pub stream_map: Option<PathBuf>,
    /// Map local three-sigma surface brightness limits in mag/arcsec^2 from non-overlapping boxes
    #[arg(long, value_name = "NEW.fits")]
    pub depth_map: Option<PathBuf>,
    /// Box side for the depth measurement in detector pixels. Default 10
    #[arg(long, requires = "depth_map", value_name = "PIXELS")]
    pub aperture_px: Option<usize>,
    /// Test a separate copy of the input with this many diffuse injections (1 to 256)
    #[arg(long,value_name="COUNT",value_parser=clap::value_parser!(u16).range(1..=256))]
    pub inject: Option<u16>,
    /// Seed for reproducible locations. Default 42
    #[arg(long, requires = "inject")]
    pub seed: Option<u64>,
}

impl Extra {
    pub fn joint(&self, o: &Options) -> bool {
        !self.add.is_empty() || Path::new(&o.image).is_dir()
    }
    pub fn check(&self, o: &Options) -> Result<(), String> {
        if self.coadd.is_some() && !self.joint(o) {
            return Err("--coadd needs a folder or at least one --add".into());
        }
        let mut keys = std::collections::BTreeSet::new();
        for path in [&self.coadd, &self.sky_map, &self.halo_model, &self.stream_map, &self.depth_map, &o.map]
            .into_iter()
            .flatten()
        {
            if path.symlink_metadata().is_ok()
                || !path
                    .extension()
                    .and_then(|v| v.to_str())
                    .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "fits" | "fts" | "fit"))
            {
                return Err(format!(
                    "{} already exists or lacks a FITS extension. Choose a new .fits, .fit or .fts output",
                    path.display()
                ));
            }
            let parent = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let full = parent
                .canonicalize()
                .map_err(|e| format!("{}: {e}", parent.display()))?
                .join(path.file_name().unwrap_or_default());
            if !keys.insert(full) {
                return Err("give all FITS products separate names".into());
            }
        }
        let width = self.stream_width.unwrap_or(5);
        if !(3..=63).contains(&width) || width.is_multiple_of(2) {
            return Err("--stream-width must be an odd number from 3 to 63 pixels".into());
        }
        if !(1..=512).contains(&self.aperture_px.unwrap_or(10)) {
            return Err("--aperture-px must be from 1 to 512".into());
        }
        Ok(())
    }
}

pub struct Map<'a> {
    pub w: usize,
    pub h: usize,
    pub header: Option<&'a crabfits::Header>,
}
pub struct Plane<'a> {
    pub name: &'static str,
    pub product: &'static str,
    pub unit: &'a str,
    pub data: &'a [f32],
}
impl Map<'_> {
    pub fn write(&self, path: &Path, planes: &[Plane<'_>], extra: &[Card]) -> Result<(), String> {
        let hdus = planes
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut cards = self.header.map_or_else(Vec::new, |h| fitsout::wcs_cards(h, 0., 0.));
                cards.push(text("ACPROD", p.product, "Astrocrab product"));
                if !p.unit.is_empty() {
                    cards.push(text("BUNIT", p.unit, ""));
                }
                if i == 0 {
                    cards.extend_from_slice(extra);
                }
                Hdu { name: p.name, w: self.w, h: self.h, cards, data: Data::F32(p.data) }
            })
            .collect::<Vec<_>>();
        fitsout::create(path, &hdus)
    }
    pub fn sky(&self, path: &Path, grid: &Grid) -> Result<(), String> {
        let mut sky = Vec::with_capacity(self.w * self.h);
        let mut noise = Vec::with_capacity(self.w * self.h);
        for y in 0..self.h {
            for x in 0..self.w {
                let (s, n) = grid.value(x, y, self.w, self.h);
                sky.push(s);
                noise.push(n);
            }
        }
        self.write(
            path,
            &[
                Plane { name: "SKY", product: "SKY", unit: "", data: &sky },
                Plane { name: "NOISE", product: "NOISE", unit: "", data: &noise },
            ],
            &[],
        )
    }
}

pub(super) struct Field<'a> {
    pub w: usize,
    pub h: usize,
    pub mesh: usize,
    pub threads: usize,
    pub sizes: &'a [usize],
    pub options: &'a Options,
}
impl Field<'_> {
    pub fn fit(&self, pixels: &[f32], fixed: Option<f32>) -> Result<(Grid, Value), String> {
        let Self { w, h, mesh, threads, .. } = *self;
        let mut grid = Grid::fit(pixels, w, h, mesh, fixed, threads)?;
        let mut grids =
            vec![json!({"mesh":mesh,"columns":grid.columns,"rows":grid.rows,"fallback":grid.fallback_cells})];
        let mut coarse = Vec::new();
        if self.options.extra.multiscale_sky {
            for span in [2 * mesh, 4 * mesh] {
                let next = Grid::fit(pixels, w, h, span, None, threads)?;
                let prev = coarse.last().unwrap_or(&grid);
                if (prev.columns, prev.rows) != (next.columns, next.rows) {
                    grids.push(
                        json!({"mesh":span,"columns":next.columns,"rows":next.rows,"fallback":next.fallback_cells}),
                    );
                    coarse.push(next);
                }
            }
        }
        let mut largest = 0.0f64;
        if !coarse.is_empty() {
            for (i, node) in grid.nodes.iter_mut().enumerate() {
                let x = ((i % grid.columns) as f64 + 0.5) * grid.cell_width_px;
                let y = ((i / grid.columns) as f64 + 0.5) * grid.cell_height_px;
                let mut levels = vec![f64::from(node.sky)];
                for solution in &coarse {
                    let s = solution.value(x as usize, y as usize, w, h).0;
                    largest = largest.max((f64::from(s) - f64::from(node.sky)).abs() / f64::from(node.noise));
                    levels.push(f64::from(s));
                }
                node.sky = crate::aperture::median(&mut levels) as f32;
            }
        }
        Ok((grid, json!({"grids":grids,"max_difference_in_local_sigma":largest,"fixed":fixed})))
    }
}
