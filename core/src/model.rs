//! The text recognition, with ONNX Runtime. Its library is loaded from a file beside the app.

use ort::session::{builder::GraphOptimizationLevel, Session};
use ort::value::TensorRef;
use std::path::Path;

pub struct Model {
    session: Session,
    _environment: ort::environment::Environment,
    /// The alphabet, with an empty first entry.
    pub letters: Vec<String>,
}

impl Model {
    /// threads: 0 leaves the number to ONNX Runtime, one for each core.
    pub fn new(library: &Path, model: &[u8], threads: usize) -> Result<Self, String> {
        let wrong = |e: &dyn std::fmt::Display| format!("The text recognition didn't start: {e}");
        let environment = ort::init_from(library).map_err(|e| wrong(&e))?.with_telemetry(false);
        let environment = environment.build().map_err(|e| wrong(&e))?;
        let mut builder = Session::builder(&environment)
            .map_err(|e| wrong(&e))?
            .with_optimization_level(GraphOptimizationLevel::All)
            .map_err(|e| wrong(&e))?;
        if threads > 0 {
            builder = builder.with_intra_threads(threads).map_err(|e| wrong(&e))?;
        }
        let session = builder.commit_from_memory(model).map_err(|e| wrong(&e))?;
        let alphabet = session.metadata().map_err(|e| wrong(&e))?.custom("character").unwrap_or_default();
        let mut letters = vec![String::new()];
        letters.extend(alphabet.lines().map(str::to_owned));
        letters.push(" ".into());
        Ok(Model { session, letters, _environment: environment })
    }

    /// For each step along the line: the likeliest letter and how sure it is.
    /// picture: rows of -1 (ink) to 1 (paper), one after the other.
    pub fn run(&mut self, picture: &[f32], height: usize, width: usize) -> Result<Vec<(usize, f32)>, String> {
        let input = picture.repeat(3); // it was taught in colour
        let input = TensorRef::from_array_view(([1usize, 3, height, width], &input[..])).map_err(|e| e.to_string())?;
        let out = self.session.run(ort::inputs![input]).map_err(|e| e.to_string())?;
        let (shape, values) = out[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        let letters = *shape.last().ok_or("no answer")? as usize;
        Ok(values
            .chunks_exact(letters.max(1))
            .map(|step| step.iter().copied().enumerate().fold((0, f32::MIN), |top, now| if now.1 > top.1 { now } else { top }))
            .collect())
    }
}
