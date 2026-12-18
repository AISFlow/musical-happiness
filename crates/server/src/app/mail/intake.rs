//! The messages of what a board's public links take: the notice to an organization's
//! administrators that its forms took the month's cap ([`form_quota`]), and the
//! confirmation to whoever booked a slot of office hours ([`booking`]).

mod booking;
mod form_quota;

#[cfg(test)]
pub(super) use booking::Booked;
