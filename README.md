# Hypervisor

A lightweight, resource-efficient virtualization product written in Rust, built on
Linux, QEMU, and KVM. The goal is a complete hosted hypervisor solution that can
create, run, and manage multiple independent virtual machines with their own
kernels and operating systems.

## Product direction

QEMU is the primary VM execution backend. It supplies the virtual machine model,
device emulation, and guest boot support; KVM supplies hardware-accelerated CPU
virtualization on supported Linux hosts. A thin Rust layer manages configuration,
QEMU processes, VM lifecycle, and resource allocation. Building an entire VMM and
its device models independently would exceed the intended development effort.

The complete product combines these layers. The Rust component stays small while
QEMU and KVM provide the underlying virtualization capabilities. Efficiency is a
design goal to verify through measurements, not an existing performance claim.

The intended use cases are:

- Run independent operating systems, including Linux and eventually FreeBSD and
  Windows where the host architecture and QEMU guest support permit.
- Develop, test, and debug custom kernels and operating systems in VMs.
- Run untrusted workloads behind a guest-kernel isolation boundary. This requires
  deliberate host permissions, device exposure, and QEMU process isolation before
  treating the product as suitable for hostile workloads.

## Management architecture and scale

Support a configurable number of concurrent VMs within the available resources
on one host. Multi-host scheduling is a separate future decision.

Design the management layer independently of its user interfaces from the start:

```text
Terminal CLI / future graphical UI / future Terraform provider
                         |
             Product management API
                         |
        Rust VM management service and domain logic
                         |
            QEMU backend: process control + QMP
                         |
          One QEMU process per VM, backed by KVM
```

Start with a terminal CLI. A graphical interface and a Terraform provider are
long-term product goals and must use the same management operations and state
model. Keep validation, resource accounting, and lifecycle decisions out of the
CLI. Introduce a local management service/API for persistent ownership of running
VMs; the exact transport and remote access design remain to be selected. Closing
a client must not terminate its managed VMs.

Use stable VM identifiers, persisted VM definitions, and separate desired
configuration and observed runtime state. Plan create/read/update/delete
operations with documented update/restart semantics, repeatable requests, and
structured errors. This lets a future Terraform provider reconcile declared
configuration with actual state. Model long-running operations explicitly and
serialize conflicting operations per VM while allowing independent VMs to make
progress concurrently. Recover and reconcile managed QEMU processes after a
management service restart.

Keep a dynamic VM registry and per-VM resources (disk, sockets, console, network
endpoints). Account for aggregate CPU, RAM, and storage allocations with an
explicit overcommit policy and host headroom. Increasing VM count should not
require changing the architecture; practical limits need workload measurements.

QMP means QEMU Machine Protocol: a JSON-based control connection to an already
running QEMU process. The backend uses it to query VM status, request shutdown,
and receive lifecycle events. Rust starts QEMU through operating-system process
APIs, then controls it through QMP. QMP is an internal backend interface; the
product management API also handles VM definitions, persistence, resource limits,
and operations across multiple VMs. See the
[QMP specification](https://www.qemu.org/docs/master/interop/qmp-spec.html).

## Planned product capabilities

The foreground QEMU launcher is the implemented starting point. The following
capabilities are planned; this list records product scope, not a delivery promise
or a claim that these features already exist:

- A persistent Rust management service with a shared API for the terminal CLI,
  a future graphical interface, and a future Terraform provider.
- A resource-limited, variable number of VMs on one host, stable VM IDs, persisted
  definitions, desired/observed state, and recovery after service restart.
- QMP-based status, lifecycle events, graceful shutdown, timeout handling, explicit
  forced termination, child-process reaping, and runtime resource cleanup.
- Configurable RAM/vCPUs, guest images and boot profiles, independent writable
  disks, serial consoles, networking, and aggregate resource accounting.
- Native x86-64 development first; AArch64 validation on Raspberry Pi with
  multiple concurrent Alpine VMs as the initial efficiency acceptance scenario.
  Measure memory, idle CPU, boot time, and representative workloads before
  setting scale targets.
- Broader OS and custom-kernel support, validated per architecture and boot path.
- Isolation suitable for untrusted workloads, including restricted host access,
  deliberate device exposure, and QEMU process isolation.
- Ephemeral VM jobs as described below.

## Planned ephemeral VM jobs

Run a supplied program inside a temporary VM and clean up after it finishes.
An illustrative future command (not currently implemented) is:

```sh
hypervisor job --image alpine.qcow2 --program ./my-program
```

The user supplies a guest OS image and a program or binary. The service creates a
private writable overlay or disk, boots the VM, delivers and executes the payload,
captures stdout/stderr and the guest program's exit code, then shuts down the VM
and removes temporary resources. Optional non-blocking submission can return a
job ID for later status and result retrieval; it still requires managed cleanup.

An arbitrary ISO plus a binary does not automatically execute the binary. Start
with a prepared Alpine image and a boot-time script; a small in-guest agent may
follow. Define a payload/result transport and readiness signal. The payload must
match the guest CPU architecture and OS/runtime dependencies. A QEMU exit code
alone is not the guest program's exit code, and QMP alone does not execute guest
programs or retrieve their results.

Build jobs on the shared VM lifecycle/backend rather than a second VMM. Include
execution deadlines, cancellation, reliable output/result capture, host resource
limits, and cleanup on success, failure, or timeout. Define result retention before
deleting temporary disks. Isolation for hostile code must be validated separately.

The direct-KVM string-output demo is a learning artifact, not the implementation
of this job feature. Retire it after the learning phase; its history remains in Git.

## Planned application API for VM-isolated processes

Extend ephemeral VM jobs with an application-facing API for starting programs in
separate minimal Linux VMs. An illustrative name is `spawn_vm_process()`; no such
API or micro-VM boot profile is implemented yet. Reuse the shared VM manager,
QEMU/KVM backend, guest execution mechanism, and cleanup logic.

Return an operation or workload handle first, with status, cancellation, output,
and eventual guest exit-code retrieval. Expose VM identity and network endpoints
when available. Distinguish VM running, guest execution channel ready, program
started, and application ready; a QMP running state does not establish any of the
latter conditions. Support both finite jobs and long-running services, with an
explicit policy for VM cleanup after program exit or cancellation.

A dedicated guest IP is a planned networking option. User-mode networking with
host port forwarding can provide initial service access; its guest IP is not
automatically a host-reachable endpoint. Host-reachable guest addresses require
an explicit network design, address allocation, and isolation policy. The guest
program must listen on a port, or use a defined guest agent/communication channel.

Programs require compatible guest architecture, libraries, and runtime dependencies.
Starting a VM creates a new execution environment, not a transparent continuation
of a host process with its existing memory or file descriptors. Treat small VM
size and low startup overhead as goals to measure. This feature follows reliable
multi-VM lifecycle management and guest program execution; it does not replace
the current next steps.

## First product milestone: small VMs on Raspberry Pi

The first use case is running multiple minimal Alpine Linux VMs concurrently on a
Raspberry Pi. Use a supported 64-bit Arm board with a 64-bit Linux host, working
KVM support, and enough RAM for the host and all guests. The exact board, RAM size,
and host distribution remain to be selected and validated.

Use native AArch64 guests with `qemu-system-aarch64`, the generic `virt` machine,
and KVM acceleration. The guest sees QEMU's virtual platform rather than an
emulated Raspberry Pi board. Cross-architecture software emulation is outside the
first efficiency milestone; x86 guests on an Arm host do not gain native KVM
acceleration.

Start with headless guests, serial consoles, minimal virtual devices, and explicit
per-VM RAM and vCPU settings. Each VM gets its own writable disk and control socket.
Use Alpine's AArch64 Virtual installation media to prepare a reproducible guest
image. Firmware and the guest boot path must be selected and documented during
this first boot experiment.

The milestone is complete when the Rust CLI can start, inspect, and gracefully
stop a configurable number of independent Alpine VMs concurrently on the selected
Pi, provide console and network access, and clean up child processes and runtime
resources. Record the host baseline, per-VM and total memory use, idle CPU consumption, boot time, and
behavior under a small repeatable workload. Set numerical resource targets after
measuring the selected hardware.

Architecture references:

- [QEMU system emulation and accelerators](https://www.qemu.org/docs/master/system/introduction.html)
- [QEMU Arm virt platform](https://www.qemu.org/docs/master/system/arm/virt.html)
- [Alpine Linux installation downloads](https://www.alpinelinux.org/downloads/)

## Current implementation: QEMU launcher and KVM learning prototype

The first QEMU backend boots an x86-64 live ISO in the foreground. It uses KVM,
256 MiB RAM, one vCPU, no networking, and a serial console on a Unix socket. Install
`qemu-system-x86_64` and provide read/write access to `/dev/kvm` on an x86-64 Linux
host. Software emulation is not used as a fallback.

Download the **Virtual / x86_64** ISO from the
[official Alpine downloads](https://www.alpinelinux.org/downloads/) and verify its
published SHA-256 checksum. Store images outside Git. The initial manual exercise
used Alpine 3.24.4, with SHA-256:

```text
157d353f8e54252cad2d9812a0d56bb7fa2231fc154a110e1d180d7480ef8b4f
```

```sh
cargo run -- qemu /path/to/alpine-virt-x86_64.iso
```

The launcher prints the guest console socket path. In a second terminal on the
host, connect to that path (requires `socat`):

```sh
socat STDIO,raw,echo=0 UNIX-CONNECT:/tmp/hypervisor-XXXXXX/console.sock
```

Use the actual printed path. Press Enter if the login prompt is not visible.
Log in as `root` (no password on the untouched live image). There is no persistent
guest disk, so changes inside the live guest are lost after shutdown.

The first terminal stays available for the Rust control prompt:

| Command | Behavior |
| --- | --- |
| `status` | Query the QEMU execution state, not guest readiness. |
| `pause` / `resume` | Pause or resume guest execution through QMP. |
| `shutdown` | Send `system_powerdown`, then wait up to 20 seconds for QEMU to exit. On timeout, return to the prompt without forcing termination. |
| `force-stop` | Kill and reap QEMU, then leave the control loop successfully and clean up runtime files. |
| `help` | List available commands. |

For graceful shutdown of the tested Alpine live guest, start its ACPI handler
inside the guest before issuing `shutdown` at the Rust prompt:

```sh
rc-service acpid start
```

Alternatively, run `poweroff` inside the guest. If QEMU exits while the Rust
prompt is waiting for input, press Enter there so the loop checks the process.
Closing control input is currently treated as an error and terminates QEMU.

This is a foreground learning step, not yet the long-running management service.
The launcher starts QEMU with `Command::spawn()`, creates a private per-VM runtime
directory with separate QMP and console sockets, negotiates QMP, and prints the
QEMU version. It uses `Child::try_wait()` to check for process exit between input
commands. Connection and response waits are bounded. Setup or fatal control errors
terminate and reap QEMU; valid QMP command rejections are displayed and leave the
control loop running. Runtime files are removed on normal cleanup, or retained
if process cleanup fails. QMP events are skipped during requests; continuous
monitoring remains future work.

The current QEMU product path consists of:

| File | Responsibility |
| --- | --- |
| [`src/main.rs`](src/main.rs) | CLI argument parsing and dispatch to `qemu` or `kvm-demo`. |
| [`src/qemu.rs`](src/qemu.rs) | QEMU launch, runtime resources, interactive commands, and process lifecycle. |
| [`src/qemu/qmp.rs`](src/qemu/qmp.rs) | Synchronous JSON/QMP connection, negotiation, request IDs, and typed command rejection. |

Persisted VM definitions, configurable resources, and multi-VM management remain
planned. The interactive UI and lifecycle logic still share `src/qemu.rs`; further
separation is needed for later clients. `serde_json` handles messages and
`tempfile` provides private runtime directories.

The existing direct-KVM prototype remains available through `kvm-demo`. The code
map and limitations below describe that prototype; neither backend yet implements
the Raspberry Pi milestone.

## Direct-KVM learning prototype

The current code starts one tiny x86 guest through `/dev/kvm`:

1. Open KVM and verify the KVM API version.
2. Create a VM.
3. Allocate 4 KiB of guest RAM in userspace, mapped at guest physical address `0x1000`.
4. Copy a small guest program into that RAM.
5. Register the memory region with KVM.
6. Create one vCPU.
7. Initialize the vCPU in a real-mode-like state.
8. Run the vCPU, log each `IoOut` exit, collect bytes for port `0x3f8`, and resume.
9. On `HLT`, print the collected message and stop the VM loop.

The guest is generated as raw x86 machine code from the CLI message followed by a newline.
It selects COM1 once, emits one `MOV`/`OUT` pair per message byte, and halts once
at the end:

```asm
mov dx, 0x3f8
mov al, <byte>
out dx, al
; repeat mov al / out for the remaining bytes
hlt
```

The serial console collects a complete message, ignores other ports, and replaces
invalid UTF-8 when displaying output. It is a byte collector, not a full UART
device model.

## Direct-KVM code map

Start with [`run_hello_vm()`](src/kvm/vm.rs), which connects these components:

| File | Responsibility |
| --- | --- |
| [`src/main.rs`](src/main.rs) | Application entry point. |
| [`src/kvm/device.rs`](src/kvm/device.rs) | Open KVM and check API version 12. |
| [`src/kvm/memory.rs`](src/kvm/memory.rs) | Allocate guest RAM, copy code, and register the host memory with KVM. |
| [`src/kvm/vcpu.rs`](src/kvm/vcpu.rs) | Set the initial registers and entry address. |
| [`src/kvm/vm.rs`](src/kvm/vm.rs) | Create the VM and vCPU, then handle VM exits. |
| [`src/kvm/serial.rs`](src/kvm/serial.rs) | Collect and decode serial output. |
| [`src/guest/code.rs`](src/guest/code.rs) | Define guest constants and generate machine code. |

Guest addresses refer to the guest's physical address space. KVM maps these to
memory owned by the host process. `GuestRam` must stay alive while KVM uses that
mapping; the current run function keeps it alive throughout vCPU execution.

## Run the direct-KVM demo

Use an x86-64 Linux host with KVM available, hardware virtualization enabled, and
read/write access to `/dev/kvm`. Building requires a Rust toolchain supporting
edition 2024 and Cargo. CI uses the stable Rust toolchain.

```sh
cargo run -- kvm-demo "Hello from guest"
```

Expected output (intermediate byte logs omitted):

```text
guest wrote to I/O port 0x3f8: [72]
...
serial output: Hello from guest
guest executed HLT; VM stopped successfully
```

The message is an optional argument to `kvm-demo`. Memory size and entry address
remain constants in [`src/guest/code.rs`](src/guest/code.rs).

## Tests and manual smoke test

Run the nine unit tests without access to `/dev/kvm`:

```sh
cargo test --all-targets --all-features
```

They cover the generated COM1 setup, per-byte instructions, halting with an empty
message, serial port filtering, byte collection, and invalid UTF-8 handling.
Three additional QMP tests cover negotiation and response matching around events,
typed command rejection followed by a successful request on the same connection,
and invalid greetings/EOF. The tests require local Unix socket support. They do
not execute a VM or verify the KVM memory and register setup.

On a KVM host, use `cargo run -- kvm-demo "Hello from guest"` as a manual smoke test. Verify that the output
contains `serial output: Hello from guest` followed by
`guest executed HLT; VM stopped successfully`. A successful process exit alone
is insufficient: unexpected VM exits currently also end the loop with `Ok(())`.

## Direct-KVM prototype limitations

- One VM, one vCPU, one RAM region, and a generated real-mode-style guest.
- No external guest image loader, ELF/bzImage support, or Linux boot path yet.
- Only `IoOut` and `Hlt` have dedicated handling. Other exits are logged and stop
  execution without returning an error; writes to other ports are logged but
  are not collected by the serial console.
- No automated KVM integration test; CI checks builds and pure logic only.

## Shutdown diagnostic finding (2026-11-29)

With `alpine-standard-3.24.3-x86_64.iso` and guest kernel `6.18.58-0-lts`,
`system_powerdown` was accepted but the guest did not shut down. VM identity was
confirmed with pause/resume. BusyBox acpid was running, the executable
`/etc/acpi/PWRF/00000080` invoked `poweroff`, but no events were logged.
`LNXPWRBN:00` existed without `physical_node`; the loaded `button` module's
`acpi-button` platform driver had no bound device and no Power Button input device
was registered. ACPI itself was enabled.

These symptoms closely match the reported Linux 6.18.57/6.18.58 fixed-power-button
regression; this remains the likely guest-kernel cause. The successful comparison
below strengthens that diagnosis, but also changes the Alpine release and kernel
flavor, so it does not isolate the specific regression by itself. See the
[kernel regression and patch tests](https://lore-kernel.gnuweeb.org/linux-acpi/20261024105710.593-1-ue081723%40gmail.com/t/).
The timeout, subsequent status query, and explicit `force-stop` with exit code 0
were manually confirmed. Starting acpid alone is insufficient on the affected
image.

Successful comparison image: `alpine-virt-3.22.8-x86_64.iso`, downloaded from the
[official v3.22 releases](https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/x86_64/).
SHA-256 verified against `latest-releases.yaml`:
`93ccf2243ee4fc19c78063774f92ff3d328390bae76bda5bfeaf42db46ce5059`.
The kernel version extracted from its boot image is `6.12.115-0-virt`.
Local file: `/tmp/hypervisor-learning/alpine-virt-3.22.8-x86_64.iso` (temporary,
not committed). The user successfully booted it through the same Rust launcher
with QEMU 11.1.3 and KVM. After `modprobe button`, the guest listed a Power Button
with an evdev handler. After `rc-service acpid start`, the Rust `shutdown` command
ended QEMU and returned successfully to the host shell. No Rust change was needed.
Use this image as the current manual shutdown reference.

## Next steps

1. Keep the successful comparison image and its checksum as a reproducible manual
   test baseline. Timeout, continued control, forced termination, and graceful
   shutdown have been exercised; graceful shutdown requires working guest ACPI
   support as well as a running handler.
2. Enable Alpine's ACPI power-button handler automatically where the guest boot
   setup allows it. The live-ISO test required running `rc-service acpid start`
   inside Alpine before the QMP shutdown request worked. Try configuring the
   service to start at boot in a prepared Alpine image or through a guest
   boot-time script. Verify graceful shutdown without manually starting the
   service from the console.

## Roadmap

Prioritize the QEMU-backed product path:

1. Select the Raspberry Pi model, RAM budget, and 64-bit host OS. Verify access to
   `/dev/kvm` and an actual AArch64 QEMU boot with KVM; fail clearly if KVM is
   unavailable instead of silently falling back to software emulation.
2. Boot one Alpine AArch64 guest manually with a minimal QEMU command. Document
   QEMU/firmware versions, image provenance and checksum, installation steps,
   serial console, networking, and clean shutdown. Measure baseline resource use.
3. Define the interface-independent management/domain layer and API contract,
   including stable VM IDs, persisted definitions, and runtime state. Extend the existing Rust
   QEMU backend beyond its foreground launcher. Define a
   small VM configuration (name, architecture, RAM, vCPUs, disk, and networking),
   validate it, and launch QEMU with structured process arguments.
4. Extend the existing QMP control with lifecycle event monitoring and reliable
   process-exit detection while the prompt is idle. Validate explicit
   forced shutdown, startup failures, timeouts, child reaping, and
   runtime cleanup.
5. Add a dynamic VM registry and resource accounting and validate it with multiple
   concurrent VMs. Give VMs independent writable disks, unique identifiers,
   sockets, and network endpoints. Start with user-mode networking and explicit
   SSH port forwarding; reserve host capacity when assigning guest resources.
6. Measure the multi-VM milestone on the Pi with different concurrent VM counts.
   Tune virtual devices and guest services against recorded memory, CPU,
   boot-time, and workload results. Add tests for
   configuration and process/control failures, plus an opt-in QEMU/KVM smoke test.
7. Extend guest profiles and image/boot support toward other Linux distributions,
   custom kernels, FreeBSD, and Windows. Validate support per host architecture;
   broader OS support follows the first Alpine milestone.

The direct-KVM prototype can continue as a learning aid, but reimplementing QEMU's
VMM/device functionality is outside the primary product roadmap.

## CI

GitHub Actions runs the deterministic quality checks on every push to `main` or
`master` and on pull requests:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
cargo build --all-targets --all-features
cargo build --release --all-targets --all-features
cargo rustc --release -- --emit=llvm-ir
```

Profiling tools such as flamegraph, heaptrack, Valgrind Massif, DHAT, allocator
tracking, and jemalloc stats are useful later, but should not be mandatory CI
gates yet. They need stable benchmarks and often extra host support. Until there
is a repeatable workload, CI should prove correctness and build quality while
profiling stays a manual or scheduled investigation.

## KVM vs. bare-metal VMX

In this project, Linux owns the hardware. KVM exposes virtualization through
`/dev/kvm`. On the product path, QEMU uses KVM and Rust manages QEMU through
process APIs and QMP. Only the `kvm-demo` learning path uses KVM ioctls directly
and handles vCPU exits in Rust.

In a bare-metal VMX hypervisor, the hypervisor itself boots on the machine,
configures CPU virtualization instructions directly, owns physical memory and
interrupt setup, and usually must provide much more OS-like infrastructure.

In the current prototype, KVM keeps Linux responsible for device
drivers, scheduling, memory management, interrupts, and hardware setup while this
project focuses on VM construction, vCPU state, guest memory, and VM exits.
