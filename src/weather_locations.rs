use crate::settings::WeatherSettings;
use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Deserialize)]
pub struct Province {
    pub name: String,
    pub children: Vec<City>,
}

#[derive(Deserialize)]
pub struct City {
    pub name: String,
    pub center: Option<[f64; 2]>,
    pub children: Vec<District>,
}

#[derive(Deserialize)]
pub struct District {
    pub name: String,
    pub center: Option<[f64; 2]>,
}

pub fn provinces() -> &'static [Province] {
    static DATA: OnceLock<Vec<Province>> = OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/china-regions.json"))
            .expect("bundled weather locations must be valid")
    })
}

pub fn city_name(name: &str) -> &str {
    name.trim().trim_end_matches('市')
}

pub fn selection(settings: &WeatherSettings) -> Option<(usize, usize, Option<usize>)> {
    let matches = |province: &Province| {
        province
            .children
            .iter()
            .position(|city| city_name(&city.name) == city_name(&settings.city))
    };
    let (province, city) = provinces()
        .iter()
        .enumerate()
        .filter(|(_, province)| province.name == settings.province)
        .find_map(|(index, province)| matches(province).map(|city| (index, city)))
        .or_else(|| {
            provinces()
                .iter()
                .enumerate()
                .find_map(|(index, province)| matches(province).map(|city| (index, city)))
        })?;
    let district = provinces()[province].children[city]
        .children
        .iter()
        .position(|district| district.name == settings.district);
    Some((province, city, district))
}

pub fn coordinates(settings: &WeatherSettings) -> Option<[f64; 2]> {
    let (province, city, district) = selection(settings)?;
    let city = &provinces()[province].children[city];
    if settings.district.is_empty() {
        city.center
    } else {
        city.children.get(district?)?.center
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_district_names_keep_their_city_coordinates() {
        let mut settings = WeatherSettings::default();
        settings.province = "浙江省".into();
        settings.city = "杭州市".into();
        settings.district = "西湖区".into();
        let hangzhou = coordinates(&settings).unwrap();
        settings.province = "江西省".into();
        settings.city = "南昌市".into();
        let nanchang = coordinates(&settings).unwrap();
        assert!((hangzhou[1] - 120.13).abs() < 0.05);
        assert!((nanchang[1] - 115.87).abs() < 0.05);
    }

    #[test]
    fn legacy_city_name_resolves_without_forcing_a_district() {
        let mut settings = WeatherSettings::default();
        settings.city = "上海".into();
        settings.district.clear();
        let (province, city, district) = selection(&settings).unwrap();
        assert_eq!(provinces()[province].children[city].name, "上海市");
        assert!(district.is_none());
        let [lat, lon] = coordinates(&settings).unwrap();
        assert!((lat - 31.23).abs() < 0.05 && (lon - 121.47).abs() < 0.05);
    }
}
