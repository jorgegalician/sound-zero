//! What a routing must satisfy, live or saved in a preset.
//! Thread: Main thread (pure).

use crate::{DomainError, InputId, InputKind, InputNode, MAX_HARDWARE_INPUTS, OutputNode};
use sz_protocol::ChannelPair;

pub(crate) fn validate_routing(
    inputs: &[InputNode],
    outputs: &[OutputNode],
) -> Result<(), DomainError> {
    let primary_count = outputs.iter().filter(|o| o.is_primary).count();
    if primary_count != 1 {
        return Err(DomainError::InvalidPrimaryCount(primary_count));
    }

    if !inputs
        .iter()
        .any(|i| i.id == InputId::system() && matches!(i.kind, InputKind::System))
    {
        return Err(DomainError::UnknownInput(
            InputId::system().as_str().to_owned(),
        ));
    }

    for (i, a) in outputs.iter().enumerate() {
        for b in outputs.iter().skip(i + 1) {
            if a.id == b.id {
                return Err(DomainError::DuplicateOutputId(a.id.as_str().to_owned()));
            }
            if a.channels.overlaps(b.channels) {
                return Err(DomainError::OverlappingOutputChannels {
                    first: a.channels,
                    second: b.channels,
                });
            }
        }
        for src in &a.sources {
            if !inputs.iter().any(|inp| &inp.id == src) {
                return Err(DomainError::UnknownInput(src.as_str().to_owned()));
            }
        }
        for src in a.source_gains.keys() {
            if !a.sources.contains(src) {
                return Err(DomainError::RouteNotConnected {
                    output_id: a.id.as_str().to_owned(),
                    input_id: src.as_str().to_owned(),
                });
            }
        }
    }

    // An input ID never reuses an output ID either: chains are addressed by both.
    for (i, a) in inputs.iter().enumerate() {
        for b in inputs.iter().skip(i + 1) {
            if a.id == b.id {
                return Err(DomainError::DuplicateInputId(a.id.as_str().to_owned()));
            }
        }
        if outputs.iter().any(|o| o.id.as_str() == a.id.as_str()) {
            return Err(DomainError::DuplicateInputId(a.id.as_str().to_owned()));
        }
    }

    let hardware: Vec<ChannelPair> = inputs
        .iter()
        .filter_map(|i| match i.kind {
            InputKind::Hardware { channels } => Some(channels),
            InputKind::System => None,
        })
        .collect();
    if hardware.len() > MAX_HARDWARE_INPUTS {
        return Err(DomainError::TooManyHardwareInputs(hardware.len()));
    }
    for (i, a) in hardware.iter().enumerate() {
        if let Some(b) = hardware.iter().skip(i + 1).find(|b| a.overlaps(**b)) {
            return Err(DomainError::OverlappingInputChannels {
                first: *a,
                second: *b,
            });
        }
    }

    if outputs.iter().any(|o| o.is_primary && o.mirror_primary) {
        return Err(DomainError::PrimaryCannotMirror);
    }

    Ok(())
}
