# Drivers of Linux

Ochre has drivers of its own for what it starts from and for the hardware of the common virtual
machines. For the rest there is Linux, which has a driver for nearly everything. It does not become
a part of Ochre: it runs in a virtual machine with the devices that it is to drive, and hands
Ochre what they do. If it fails, it is started again; Ochre goes on.

**Off unless chosen.** The boot menu has an entry for it (*more network and sound cards*), which puts
`vm=linux` on the kernel's command line. Without it nothing of all this runs.

**State.** Network cards by cable, and sound cards (HD Audio), on processors of AMD. So far it has only run in QEMU, which
emulates SVM, the IOMMU and the card; nobody has tried it on a real computer.

## What it needs

- a processor of AMD with SVM and nested pages, turned on in the firmware ("SVM Mode");
- an IOMMU that is turned on in the firmware. Without one Linux runs, but gets no device: a device
  could read and write all memory;
- the guest kernel in the image: `guest/build.sh` before `ochre build` (some minutes; it fetches
  Linux 7.0 as it was published, and checks its sum).

## Which devices it gets

All network cards that no driver of Ochre has taken, and a sound card if Ochre has none that works.
More can be named by vendor and device; Ochre's
drivers then leave them alone:

    vm=linux linux.pci=8086:10d3,10ec:8168

A device must have MSI or MSI-X, and registers in memory. The guest kernel has the drivers that
`guest/linux/config` names: Intel (e1000, e1000e, igb, igc) and Realtek (r8169) for the network, HD Audio with the usual codecs for
sound.

In Ochre the network card is then called `linux`. The cards of the computer and the end of that
cable are on one bridge in Linux, so Ochre has an address of its own in the network, by DHCP as ever.

Samples go over a line of their own, which is a second virtual network card without a bridge. Linux
says when it can take more of them; the volume stays with Ochre.

## How it is held in

| It could | but |
|----------|-----|
| read or write memory of Ochre | nested pages: it has the pages that it was given, and no other addresses |
| let a device do so | the IOMMU: the device has the same pages |
| let a device make up an interrupt of Ochre | the IOMMU's table of interrupts: a device says a number below 256, and only those with an entry come |
| tell a device its own interrupts | what it writes there stays in Ochre (`libs/system/guest/src/given.rs`) |
| keep the processor | the interrupts of Ochre end its run |
| confuse Ochre | Ochre never reads an instruction of it. All that it can ask for is ports and registers of the processor; what it leaves in memory for its network card is checked (`virtio.rs`) |

What it *can* do: read and change what goes through its network cards, as the network itself can.

## The pieces

| Piece | Where |
|-------|-------|
| The machine, its memory, the IOMMU | `kernel/src/arch/x86_64/vm` |
| What Linux sees: interrupt controller, `cpuid`, PCI, network card, and how it is started | `libs/system/guest` (tests on the host) |
| The configuration of the kernel, and its only program (network, sound) | `guest` |

Linux is not patched. It knows machines without a PC's hardware as cells of the Jailhouse
hypervisor, and this machine says that it is one. Parts of `libs/system/guest` come from
[Veda](https://github.com/vahmoh/Veda) by Vahid Mohammadi (GPL-3.0-only), as their files say; the
idea to use Linux for drivers in this way does too.

## Tests

Boot cases `vm` and `vm-device` (a small program and a device that try to get out), `vm-linux`,
`vm-lan` (a card of the computer goes to Linux, and Ochre gets its address through it), `vm-sound` (the
same with a sound card, which is heard) and `vm-restart` (Linux fails, and the network comes back). [TESTING.md](TESTING.md) tells how to run them.
