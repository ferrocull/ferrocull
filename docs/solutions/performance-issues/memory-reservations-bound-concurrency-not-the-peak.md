---
title: Memory reservations bound how many decodes run, not the peak
date: 2026-12-26
last_updated: 2026-12-31
category: performance-issues
module: ferrocull-core memory budgets and thumbnails
problem_type: performance_issue
component: service_layer
severity: medium
symptoms:
  - Decodes run three to five at a time on a machine with 32 threads
  - A smaller reservation makes the process peak higher
  - A smaller read window makes a RAW scan slower
root_cause: memory_accounting
resolution_type: code_fix
applies_when:
  - Changing how much memory a decode reserves, or how long it holds it
  - Changing the window through which a RAW file is searched
  - Changing how a large buffer grows
  - Decoding or measuring many photos outside the reservations
tags: [memory-budget, reservation, raw, preview, benchmark, allocator]
---

# Memory reservations bound how many decodes run, not the peak

## Problem

Decodes wait on shared budgets (`FILE_BODIES`, `PIXELS`, `COEFFICIENTS` in `memory_budget.rs`). Two callers reserved more than they used, so few files were processed at once: a RAW file with its preview at the end reserved its whole size, and a rotated preview kept room for a rotated copy while it was encoded.

## What Didn't Work

Reserving exactly what is held looked safe, as each file then uses less. Measured, it was not:

- **Giving back everything but the image before the encode.** More decodes start in the freed room, and the allocator keeps pages that were freed. For 32 JPEGs of 45 megapixels, keeping a third on top of the image raised the median peak from 2236 to 2479 MB. Keeping half on top did not raise it.
- **A 16 MB window that is scanned again from an open SOI.** Every thread read the same bytes several times, the search was limited by memory bandwidth, and CPU time tripled.
- **An 8 MiB window with a separate buffer for the preview.** It was fast for previews at the end of the file. For previews near the front, which are the usual case, the peak rose from about 500 to 587 MB.
- **A 64 MiB window that grows step by step.** Its peak looked level with `main` over a few rounds, whose ranges overlapped. Over 30 rounds the median was 537 MB against 487.

## Solution

- The scanner reads a frame header as soon as it is complete, so the window can drop everything that is not part of a possible preview. It still holds up to `SEARCH_WINDOW`, enough for the largest preview seen, so that one is not read twice.
- That window takes its memory in one allocation (`FileWindow::reserve_all`). Only the pages that are written are backed, and all of them go back to the system when it is freed. This alone took the peak from above `main` to a fifth below it, and made it nearly the same in every run.
- A rotated preview is encoded from the stored image through a view (`Oriented`), and `Reservation::shrink_to` gives back half of the room for the second copy.

On a Ryzen 9 9950X, 64 RAW files of 200 MB with the preview last went from about 1.9 to 0.6 s, and their peak from 1120 to 380 MB. With the preview near the front, the time was level or better and the peak went from 490 to 390 MB. 16 rotated progressive JPEGs of 100 megapixels took about a quarter less time with the same peak.

## Why This Works

A reservation is an admission rule. It says how many files may run, and the peak follows from that number, what each one really allocates, and what the allocator keeps. Lowering a reservation raises the first and leaves the other two as they were. The last one is large: glibc serves a buffer that grows through medium sizes from its heaps and keeps much of what is freed, for each thread.

## What the Allocator Keeps, and the Fixed Threshold

The app itself no longer lets glibc do that for large buffers: `return_freed_memory` in `crates/ferrocull/src/main.rs` fixes the size from which a buffer goes back to the system. By default glibc raises that size, up to 32 MB, each time such a buffer is freed, so after a few photos every thread keeps the pictures it decoded.

The background sharpness check showed it: checking 286 RAW files peaked at 2.0 GB, against 0.2 GB for the scan alone, and 1.8 GB stayed in use. An estimate from the buffers in the code had given 55 MB a photo. Neither fewer photos at once nor fewer model threads lowered it, which rules out what the code holds. `GLIBC_TUNABLES=glibc.malloc.mmap_threshold=1048576` did, without a rebuild: 0.6 GB, on 286 and on 1144 files. Setting the threshold cost some time, about 20 s against 14 for the 286 files.

The numbers in the sections above were measured before that, with the default. Benchmarks under `crates/ferrocull-core/examples/` do not run `main.rs`, so they still have it.

## Prevention

After a change to what a decode reserves or how long it holds it, measure time and peak resident memory against `main`, with the versions interleaved and enough rounds that the medians settle (20 or more when a run takes under a second), on sets that stress different limits: 45 and 100 megapixel images, baseline and progressive, 4:4:4, and RAW files with the preview at the front and at the end. One set is not enough: each failed attempt above improved the set it was written for. No test can hold this, since the unit tests see the reservations and not the peak.
