use super::{BTreeMap, Deserialize, Serialize, Value, valid_id, valid_name};
#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Type {
    Bool,
    Int,
    Float,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Setting {
    pub id: String,
    name: String,
    #[serde(rename = "type")]
    kind: Type,
    #[serde(skip_serializing_if = "Option::is_none")]
    min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max: Option<f64>,
    #[serde(rename = "default")]
    pub default: Value,
}
impl Setting {
    fn number(&self, v: &Value) -> Option<f32> {
        if matches!(self.kind, Type::Bool) {
            if self.min.is_some() || self.max.is_some() {
                return None;
            }
            return Some(u8::from(v.as_bool()?) as f32);
        }
        let (lo, hi, x) = (self.min?, self.max?, v.as_f64()?);
        if !(lo < hi && lo <= x && x <= hi)
            || !((lo as f32).is_finite() && (hi as f32).is_finite() && (lo as f32) < (hi as f32))
        {
            return None;
        }
        if matches!(self.kind, Type::Int)
            && [lo, hi, x]
                .iter()
                .any(|n| n.fract() != 0. || n.abs() > 16777216.)
        {
            return None;
        }
        Some(x as f32)
    }
}
/// Optional presentation metadata. Every control still refers to a
/// validated setting. A layout cannot declare code, URLs, or new commands.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Layout {
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grid: Option<Grid>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Grid {
    columns: Vec<String>,
    labels: [String; 2],
    rows: Vec<Row>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    name: String,
    ids: Vec<String>,
}
impl Layout {
    pub fn validate(&self, schema: &[Setting]) -> Result<(), String> {
        let invalid = "模块设置布局无效。";
        if schema.is_empty()
            || self.hint.as_ref().is_some_and(|h| {
                h.trim().is_empty() || h.len() > 512 || h.chars().any(char::is_control)
            })
        {
            return Err(invalid.into());
        }
        let Some(grid) = &self.grid else {
            return Ok(());
        };
        let mut used = std::collections::BTreeSet::new();
        if !(1..=3).contains(&grid.columns.len())
            || grid.rows.is_empty()
            || grid.labels[0] == grid.labels[1]
            || grid
                .columns
                .iter()
                .chain(&grid.labels)
                .any(|s| !valid_name(s))
        {
            return Err(invalid.into());
        }
        for row in &grid.rows {
            if !valid_name(&row.name)
                || row.ids.len() != grid.columns.len()
                || row.ids.iter().any(|id| {
                    !used.insert(id)
                        || !schema
                            .iter()
                            .any(|s| &s.id == id && matches!(s.kind, Type::Bool))
                })
            {
                return Err(invalid.into());
            }
        }
        Ok(())
    }
}

pub(super) fn resolve(
    schema: &[Setting],
    values: &BTreeMap<String, Value>,
) -> Result<Vec<f32>, String> {
    if schema.len() > 32 || values.keys().any(|k| !schema.iter().any(|s| &s.id == k)) {
        return Err("模块设置过多或包含未声明的设置。".into());
    }
    schema
        .iter()
        .enumerate()
        .map(|(i, s)| {
            if !valid_id(&s.id)
                || !valid_name(&s.name)
                || schema[..i].iter().any(|p| p.id == s.id)
                || s.number(&s.default).is_none()
            {
                return Err("模块设置声明无效，请检查标识、名称、范围和默认值。".into());
            }
            s.number(values.get(&s.id).unwrap_or(&s.default))
                .ok_or_else(|| format!("{} 的类型或范围无效。", s.name))
        })
        .collect()
}
