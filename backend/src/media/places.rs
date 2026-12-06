//! Offline reverse geocoding from the GeoNames gazetteer (CC BY 4.0,
//! <https://www.geonames.org>). Coordinates never leave the server.
//!
//! Reads `cities1000.txt`, `admin1CodesASCII.txt` and `countryInfo.txt` from
//! the configured directory (the OS image installs them to
//! `/usr/share/feather/geonames`). Without the files, places stay empty.

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader},
    path::Path,
};

/// Farther than this from any known town, a photo gets only its country.
const MAX_TOWN_KM: f64 = 40.0;
/// Farther than this, no place at all (open sea, polar regions).
const MAX_COUNTRY_KM: f64 = 250.0;

struct City {
    lat: f32,
    lon: f32,
    name: String,
    admin: Option<u32>,
    country: u16,
}

pub struct Gazetteer {
    cities: Vec<City>,
    /// 1° cells → city indices.
    grid: HashMap<(i16, i16), Vec<u32>>,
    admins: Vec<String>,
    countries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// "Lisbon, Lisbon, Portugal" style label, without repeated parts.
    pub label: String,
    pub country: String,
}

fn cell(lat: f64, lon: f64) -> (i16, i16) {
    (lat.floor() as i16, lon.floor() as i16)
}

fn km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dp = (lat2 - lat1).to_radians();
    let dl = (lon2 - lon1).to_radians();
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    6371.0 * 2.0 * a.sqrt().min(1.0).asin()
}

impl Gazetteer {
    pub fn load(dir: &Path) -> std::io::Result<Self> {
        let mut countries = Vec::new();
        let mut country_index: HashMap<String, u16> = HashMap::new();
        for line in BufReader::new(fs::File::open(dir.join("countryInfo.txt"))?).lines() {
            let line = line?;
            if line.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() > 4 && cols[0].len() == 2 {
                country_index.insert(cols[0].to_owned(), countries.len() as u16);
                countries.push(cols[4].to_owned());
            }
        }
        let mut admins = Vec::new();
        let mut admin_index: HashMap<String, u32> = HashMap::new();
        if let Ok(file) = fs::File::open(dir.join("admin1CodesASCII.txt")) {
            for line in BufReader::new(file).lines() {
                let line = line?;
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() > 1 {
                    admin_index.insert(cols[0].to_owned(), admins.len() as u32);
                    admins.push(cols[1].to_owned());
                }
            }
        }
        let mut cities = Vec::new();
        let mut grid: HashMap<(i16, i16), Vec<u32>> = HashMap::new();
        for line in BufReader::new(fs::File::open(dir.join("cities1000.txt"))?).lines() {
            let line = line?;
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 11 {
                continue;
            }
            let (Ok(lat), Ok(lon)) = (cols[4].parse::<f64>(), cols[5].parse::<f64>()) else { continue };
            let Some(&country) = country_index.get(cols[8]) else { continue };
            let admin = admin_index.get(&format!("{}.{}", cols[8], cols[10])).copied();
            grid.entry(cell(lat, lon)).or_default().push(cities.len() as u32);
            cities.push(City { lat: lat as f32, lon: lon as f32, name: cols[1].to_owned(), admin, country });
        }
        if cities.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "the GeoNames city list is empty"));
        }
        Ok(Self { cities, grid, admins, countries })
    }

    pub fn len(&self) -> usize {
        self.cities.len()
    }

    pub fn lookup(&self, lat: f64, lon: f64) -> Option<Place> {
        if !(lat.is_finite() && lon.is_finite()) {
            return None;
        }
        let (cy, cx) = cell(lat, lon);
        let mut best: Option<(f64, &City)> = None;
        // Widen the search ring until something is found (at most ±3°).
        for ring in 1..=3i16 {
            for dy in -ring..=ring {
                for dx in -ring..=ring {
                    let x = ((cx + dx + 180).rem_euclid(360)) - 180;
                    for &i in self.grid.get(&(cy + dy, x)).into_iter().flatten() {
                        let c = &self.cities[i as usize];
                        let d = km(lat, lon, f64::from(c.lat), f64::from(c.lon));
                        if best.is_none_or(|(b, _)| d < b) {
                            best = Some((d, c));
                        }
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        let (distance, city) = best?;
        if distance > MAX_COUNTRY_KM {
            return None;
        }
        let country = self.countries[city.country as usize].clone();
        if distance > MAX_TOWN_KM {
            return Some(Place { label: country.clone(), country });
        }
        let mut parts = vec![city.name.clone()];
        if let Some(admin) = city.admin.map(|a| self.admins[a as usize].clone())
            && admin != city.name
        {
            parts.push(admin);
        }
        parts.push(country.clone());
        Some(Place { label: parts.join(", "), country })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_town_with_region_and_country() {
        let dir = std::env::temp_dir().join(format!("feather-geonames-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // Real GeoNames rows (trimmed columns are not read).
        fs::write(dir.join("countryInfo.txt"), "#ISO\tISO3\tISO-Numeric\tfips\tCountry\nPT\tPRT\t620\tPO\tPortugal\nFR\tFRA\t250\tFR\tFrance\n").unwrap();
        fs::write(dir.join("admin1CodesASCII.txt"), "PT.14\tLisbon\tLisbon\t2267056\nFR.11\tÎle-de-France\tIle-de-France\t3012874\n").unwrap();
        fs::write(
            dir.join("cities1000.txt"),
            "2267057\tLisbon\tLisbon\t\t38.72509\t-9.1498\tP\tPPLC\tPT\t\t14\t\t\t\t517802\n\
             2988507\tParis\tParis\t\t48.85341\t2.3488\tP\tPPLC\tFR\t\t11\t\t\t\t2138551\n",
        )
        .unwrap();
        let g = Gazetteer::load(&dir).unwrap();
        assert_eq!(g.len(), 2);
        let lisbon = g.lookup(38.7139, -9.1394).unwrap();
        assert_eq!(lisbon.label, "Lisbon, Portugal");
        assert_eq!(lisbon.country, "Portugal");
        assert_eq!(g.lookup(48.8584, 2.2945).unwrap().label, "Paris, Île-de-France, France");
        // ~110 km out to sea: country only. Mid-Atlantic: nothing.
        assert_eq!(g.lookup(38.7, -10.4).unwrap().label, "Portugal");
        assert!(g.lookup(30.0, -40.0).is_none());
        fs::remove_dir_all(&dir).ok();
    }
}
