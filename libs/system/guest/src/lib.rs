//! What a virtual machine sees that has no hardware of its own. Nothing here touches the real
//! processor: the kernel of Ochre runs the machine (`arch::vm`) and asks here for the answers.
//!
//! The machine is what Linux knows, without a patch, as a cell of Jailhouse: processors with an
//! x2APIC, memory, PCI, and none of a PC's other hardware. Nothing needs to understand an
//! instruction of the machine, which is where such systems have most of their holes: all of it is
//! ports and registers of the processor, which the hardware tells apart.

#![no_std]

extern crate alloc;

pub mod boot;
pub mod config;
pub mod cpuid;
pub mod given;
pub mod lapic;
pub mod pci;
pub mod virtio;
