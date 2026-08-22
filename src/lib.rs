use std::time::Duration;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub mod processorderitem {
    tonic::include_proto!("processorderitem");
}

pub mod inventoryserviceapi {
    tonic::include_proto!("inventoryserviceapi");
}

pub fn env_duration(name: &str, fallback: Duration) -> Result<Duration, String> {
    let Ok(value) = std::env::var(name) else {
        return Ok(fallback);
    };
    let (number, multiplier) = if let Some(number) = value.strip_suffix("ms") {
        (number, 0.001)
    } else if let Some(number) = value.strip_suffix('s') {
        (number, 1.0)
    } else if let Some(number) = value.strip_suffix('m') {
        (number, 60.0)
    } else {
        (value.as_str(), 1.0)
    };
    let amount: f64 = number
        .parse()
        .map_err(|_| format!("{name} must be a duration, got {value:?}"))?;
    if amount < 0.0 {
        return Err(format!("{name} must not be negative"));
    }
    Ok(Duration::from_secs_f64(amount * multiplier))
}
