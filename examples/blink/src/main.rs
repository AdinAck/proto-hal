//! Blink the LED of a NUCLEO-G431RB or a NUCLEO-G474RE, connected to pin PA5.

#![no_std]
#![no_main]

use cortex_m::asm;
use cortex_m_rt::entry;
use g474::{gpioa, modify, rcc};
use panic_halt as _;

/// At least half of a second, as the core runs at 16 MHz after a reset.
const DELAY: u32 = 8_000_000;

#[entry]
fn main() -> ! {
    // SAFETY: the resources are acquired once
    let p = unsafe { g474::acquire() };

    modify! {
        rcc::ahb2enr::gpioaen(p.rcc.ahb2enr.gpioaen) => Enabled
    };

    // note: a peripheral cannot be accessed until two cycles after its clock is enabled
    asm::delay(2);

    modify! {
        gpioa::moder::mode5(p.gpioa.moder.mode5) => Output
    };

    let mut low = modify! {
        gpioa::odr::od5(p.gpioa.odr.od5) => Low
    };

    loop {
        let high = modify! {
            gpioa::odr::od5(low) => High
        };
        asm::delay(DELAY);

        low = modify! {
            gpioa::odr::od5(high) => Low
        };
        asm::delay(DELAY);
    }
}
