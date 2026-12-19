//! Whole-machine execution state; diagnostics remain detached.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(Fdc {
    controller,
    drive,
    glue
});
impl Fdc {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if let Some((track, side, index)) = self.controller.state_physical_selection() {
            let image = self.drive.image().ok_or(StateError::Invalid(
                "physical floppy selection without media",
            ))?;
            if !image.is_dmk()
                || index
                    >= image
                        .sector_ids(track, side)
                        .map_err(|_| StateError::Invalid("physical floppy track selection"))?
                        .len()
            {
                return Err(StateError::Invalid("physical floppy ID selection"));
            }
        }
        Ok(())
    }
}
