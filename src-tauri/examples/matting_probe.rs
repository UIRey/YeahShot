use ort::{session::Session, value::Tensor};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("model file");
    let started = Instant::now();
    let mut builder = Session::builder(&ort::init().build()?)?.with_intra_threads(6)?;
    #[cfg(feature = "directml")]
    if std::env::var_os("YS_PROBE_DML").is_some() {
        builder = builder
            .with_parallel_execution(false)?
            .with_memory_pattern(false)?
            .with_execution_providers([ort::ep::DirectML::default().build().error_on_failure()])?;
    }
    let mut session = builder.commit_from_file(path)?;
    println!(
        "load {:?} {:?} {:?}",
        started.elapsed(),
        session.inputs(),
        session.outputs()
    );
    let side = args.next().unwrap_or("1024".into()).parse::<usize>()?;
    let input = Tensor::from_array(([1, 3, side, side], vec![0f32; 3 * side * side]))?;
    for _ in 0..3 {
        let now = Instant::now();
        let output = session.run(ort::inputs![&input])?;
        println!("run {:?} {:?}", now.elapsed(), output[0].dtype());
    }
    Ok(())
}
