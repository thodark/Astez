# `bioaz` — Bioinformatics & Clinical Medicine Library for Astez

`bioaz` is the first official reusable library for the **Astez (`.az`)** programming language. Every function runs identically on both the **Astez Register VM** (`vyloz run`) and **Native AOT** (`vyloz build --release`).

## Modules

- `bioaz.seq` — 2-bit DNA/RNA encoding, `reverse_complement`, `transcribe`, `gc_content`, `shannon_entropy`, `melting_temp_tm`, NCBI Table 1 `translate`, and 6-frame `find_orfs`.
- `bioaz.fastq` — Streaming `stream_fastq_qc` (zero full-file buffering + O(1) `with arena`), `parse_fasta_text`, `parse_fastq_file`, Phred+33 error probability & 3' quality trimming.
- `bioaz.kmer` — Packed 2-bit `i64` k-mers (up to 31-mers), `canonical_kmer`, rolling-window `count_kmers_canonical`.
- `bioaz.align` — Linear-space `smith_waterman`, `needleman_wunsch`, `call_snps`, and `ti_tv_ratio`.
- `bioaz.clinical` — `bmi`, `map_bp`, 2021 CKD-EPI `egfr_ckd_epi_2021`, `qtc_bazett`, `qtc_fridericia`, `pk_one_compartment`, `news2_score`, and `log2_fold_change`.

## Quick Start

```astez
import bioaz
from bioaz.seq import Orf, find_orfs
from bioaz.fastq import QcSummary, stream_fastq_qc

dna := "ATGGCCATTGTAATGGGCCGCTGAAAGGGTGCCCGATAG"
print("GC% = $(bioaz.gc_content(dna))")
print("Protein = $(bioaz.translate(dna))")
```

Run tests:
```bash
vyloz test libs/bioaz/tests/bioaz_test.az
```
