use super::*;
use crate::state::codec::state_enum;
state_enum!(FddMode {
    Native = 0,
    Turbo = 1,
});
