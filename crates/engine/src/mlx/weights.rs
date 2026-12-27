//! A model's numbers by name, and the few kinds of layers that both models are made of.

use super::{Op, number};
use crate::{Error, Result, store};
use mlx_rs::{
    Array, Dtype,
    fast::layer_norm,
    ops::{DequantizeOptions, QuantizedMatmulOptions, conv1d, dequantize, matmul, quantized_matmul},
    transforms::eval,
};
use serde_json::Value;
use std::{collections::HashMap, fs, path::Path};

pub struct Weights {
    arrays: HashMap<String, Array>,
    /// Group size and bits, when some of the layers are packed.
    packing: Option<(i32, i32)>,
}

impl Weights {
    /// Reads every `.safetensors` in `folder`. `rename` gives the name a weight goes by here, or `None` to leave it out.
    pub fn load(folder: &Path, config: &Value, half: Dtype, rename: impl Fn(&str, Array) -> Op<Option<(String, Array)>>) -> Result<Self> {
        let incomplete = || Error::ModelIncomplete(store::name(folder));
        let mut arrays = HashMap::new();
        for file in fs::read_dir(folder).map_err(|_| incomplete())?.flatten() {
            if file.path().extension().is_none_or(|e| e != "safetensors") {
                continue;
            }
            for (name, array) in Array::load_safetensors(file.path()).map_err(|_| incomplete())? {
                let Some((name, array)) = rename(&name, array)? else { continue };
                // Half precision throughout: full-precision models gain nothing from the rest.
                let array = if array.dtype() == Dtype::Float32 { array.as_dtype(half)? } else { array };
                arrays.insert(name, array);
            }
        }
        let quantization = &config["quantization"];
        let packing = quantization["group_size"].as_i64().zip(quantization["bits"].as_i64()).map(|(g, b)| (g as i32, b as i32));
        let weights = Self { arrays, packing };
        eval(weights.arrays.values())?;
        Ok(weights)
    }

    pub fn find(&self, name: &str) -> Option<&Array> {
        self.arrays.get(name)
    }

    pub fn has(&self, name: &str) -> bool {
        self.arrays.contains_key(name)
    }

    pub fn insert(&mut self, name: &str, array: Array) {
        self.arrays.insert(name.into(), array);
    }

    /// A weight that must be there. A model without it stops this one request; see `Speech`.
    pub fn get(&self, name: &str) -> &Array {
        self.arrays.get(name).unwrap_or_else(|| panic!("the model has no “{name}”"))
    }

    fn packed(&self, name: &str) -> Option<(&Array, i32, i32)> {
        let (group, bits) = self.packing?;
        Some((self.find(&format!("{name}.scales"))?, group, bits))
    }

    fn add_bias(&self, name: &str, x: Array) -> Array {
        self.find(&format!("{name}.bias")).map_or(x.clone(), |bias| x + bias)
    }

    /// Multiplies by the layer's weights, without its bias.
    pub fn project(&self, name: &str, x: &Array) -> Op<Array> {
        let weight = self.get(&format!("{name}.weight"));
        match self.packed(name) {
            Some((scales, group, bits)) => {
                let options = QuantizedMatmulOptions { group_size: Some(group), bits: Some(bits), transpose: true, ..Default::default() };
                Ok(quantized_matmul(x, weight, scales, self.find(&format!("{name}.biases")), options)?)
            }
            None => matmul(x, weight.t()),
        }
    }

    pub fn linear(&self, name: &str, x: &Array) -> Op<Array> {
        Ok(self.add_bias(name, self.project(name, x)?))
    }

    pub fn norm(&self, name: &str, x: &Array) -> Op<Array> {
        layer_norm(x, self.get(&format!("{name}.weight")), self.find(&format!("{name}.bias")), 1e-5)
    }

    pub fn conv1d(&self, name: &str, x: &Array, stride: i32, padding: i32, groups: i32) -> Op<Array> {
        Ok(self.add_bias(name, conv1d(x, self.get(&format!("{name}.weight")), stride, padding, 1, groups)?))
    }

    /// The rows of an embedding for `ids`.
    pub fn embed(&self, name: &str, ids: &Array) -> Op<Array> {
        let rows = self.get(&format!("{name}.weight")).take_axis(ids, 0)?;
        let Some((scales, group, bits)) = self.packed(name) else { return Ok(rows) };
        let options = DequantizeOptions { group_size: Some(group), bits: Some(bits), ..Default::default() };
        let biases = self.get(&format!("{name}.biases")).take_axis(ids, 0)?;
        Ok(dequantize(rows, scales.take_axis(ids, 0)?, &biases, options)?)
    }

    pub fn times(x: &Array, value: f32) -> Op<Array> {
        Ok(x * number(value, x)?)
    }
}
