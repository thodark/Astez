# `bioaz` — Bioinformatics & Clinical Medicine Library for Astez

`bioaz` is the first official reusable library for the **Astez (`.az`)** programming language. Every function runs identically on both the **Astez Register VM** (`vyloz run`) and **Native AOT** (`vyloz build --release`).

## Modules

- `bioaz.seq` — 2-bit DNA/RNA encoding, `reverse_complement`, `transcribe`, `gc_content`, `shannon_entropy`, `melting_temp_tm`, NCBI Table 1 `translate`, and 6-frame `find_orfs`.
- `bioaz.fastq` — Streaming `stream_fastq_qc` (zero full-file buffering + O(1) `with arena`), `parse_fasta_text`, `parse_fastq_file`, Phred+33 error probability & 3' quality trimming.
- `bioaz.kmer` — Packed 2-bit `i64` k-mers (up to 31-mers), `canonical_kmer`, rolling-window `count_kmers_canonical`.
- `bioaz.align` — Linear-space `smith_waterman`, `needleman_wunsch`, `call_snps`, and `ti_tv_ratio`.
- `bioaz.clinical` — Validated clinical formulas returning `f64 ! str` / `i64 ! str` (`bmi`, `map_bp`, 2021 CKD-EPI `egfr_ckd_epi_2021`, `qtc_bazett`, `qtc_fridericia`, `pk_one_compartment`, `news2_score`, `log2_fold_change`) with explicit rejection of `NaN`, `Inf`, and out-of-range vitals/inputs.

## Quick Start

```astez
import bioaz
from bioaz.seq import Orf, find_orfs
from bioaz.fastq import QcSummary, stream_fastq_qc

dna := "ATGGCCATTGTAATGGGCCGCTGAAAGGGTGCCCGATAG"
print("GC% = $(bioaz.gc_content(dna))")
print("Protein = $(bioaz.translate(dna))")
```

Run tests on both the Register VM and Native AOT backends:
```bash
vyloz test --both libs/bioaz/tests/bioaz_test.az
```

## Clinical & Research Disclaimer

`bioaz.clinical` implements published clinical equations (CKD-EPI 2021, NEWS2, Bazett/Fridericia QTc, MAP, BMI, 1-compartment PK) strictly for **research, education, and internal tooling**. It is **not** certified as medical software or Clinical Decision Support Software (CDSS) for direct patient diagnosis or treatment without independent clinical verification and regulatory approval.
