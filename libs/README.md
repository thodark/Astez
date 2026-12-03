# Astez Official Library Ecosystem (`libs/` — 25 Libraries)

All 25 libraries below are dual-mode compatible: every library runs on both the **Register VM** (`vyloz run` / `vyloz test`) and **Native AOT** (`vyloz build --release`).

## Quick Usage

Because Astez automatically resolves packages in `libs/<name>/`, any `.az` script or project in the workspace can import them directly:

```astez
from bioaz.seq import translate, find_orfs
from chemaz import molar_mass
from statz import linear_regression
from hashaz import crc32
```

Run the entire 25-library test suite (`31` tests) at once:
```bash
vyloz test libs
```

Or scaffold your own new library:
```bash
vyloz new --lib my_lib
```

---

## Catalog (25 Libraries)

### Science, Bioinformatics & Medicine
| Library | Purpose | Key Exports |
| :--- | :--- | :--- |
| [`bioaz`](bioaz/) | Genomics, FASTQ streaming, k-mers, alignment & clinical | `translate`, `find_orfs`, `stream_fastq_qc`, `count_kmers_canonical`, `smith_waterman`, `egfr_ckd_epi_2021`, `news2_score` |
| [`chemaz`](chemaz/) | Molecular formula molar mass, gas laws, pH & Lipinski | `atomic_weight`, `molar_mass`, `atom_count`, `ph_from_h`, `henderson_hasselbalch`, `lipinski_pass`, `arrhenius_rate` |
| [`medimg`](medimg/) | 2D biomedical grayscale image filtering & thresholding | `Image2D`, `otsu_threshold`, `sobel_edge_magnitude`, `box_blur_3x3`, `threshold_binary`, `contrast_stretch` |
| [`epidemic`](epidemic/) | Epidemiology, diagnostic stats & SIR epidemic model | `sensitivity`, `specificity`, `bayes_post_test_prob`, `odds_ratio`, `simulate_sir`, `herd_immunity_threshold` |
| [`signalaz`](signalaz/) | 1D DSP, ECG R-wave BPM, filters & DFT spectrum | `moving_average`, `ema_filter`, `convolve_1d`, `peak_detect`, `heart_rate_bpm`, `hann_window`, `dft_magnitude` |

### Mathematics, Statistics & Machine Learning
| Library | Purpose | Key Exports |
| :--- | :--- | :--- |
| [`statz`](statz/) | Descriptive stats, quantiles, regression & hypothesis tests | `mean`, `std_dev`, `median`, `iqr`, `pearson_corr`, `linear_regression`, `welch_t_stat`, `normal_cdf` |
| [`linalg`](linalg/) | 3D vectors, flat dense matrices & linear solver | `Vec3`, `Matrix`, `mat_mul`, `mat_transpose`, `mat_det_3x3`, `solve_linear_gauss` |
| [`mlaz`](mlaz/) | Activations, losses, similarity, logistic reg, k-NN, k-means | `sigmoid`, `softmax`, `cosine_similarity`, `fit_logistic_1d`, `knn_classify_2d`, `kmeans_1d_centroids` |
| [`numaz`](numaz/) | Numerical integration, polynomials, primes & combinatorics | `poly_eval`, `trapz`, `simpson_uniform`, `linear_interp`, `sieve_primes`, `mod_pow`, `n_choose_k` |
| [`randaz`](randaz/) | Deterministic PRNG, Gaussian, exponential & shuffle | `Rng`, `make_rng`, `next_range`, `next_gaussian`, `next_exponential`, `shuffle_i64` |

### Algorithms & Data Structures
| Library | Purpose | Key Exports |
| :--- | :--- | :--- |
| [`sortaz`](sortaz/) | Quicksort, mergesort, binary search & bounds | `quicksort_i64`, `mergesort_i64`, `quicksort_f64`, `binary_search_i64`, `lower_bound_i64`, `kth_smallest_i64` |
| [`dsaz`](dsaz/) | Heap, ring buffer, DSU, Fenwick tree & BitSet | `MinHeap`, `RingBuf`, `Dsu`, `FenwickTree`, `BitSet` |
| [`graphaz`](graphaz/) | Graph traversals, shortest paths, DAG & MST | `Graph`, `bfs_distances`, `dfs_order`, `dijkstra`, `toposort`, `has_cycle_directed`, `kruskal_mst_weight` |
| [`textalg`](textalg/) | KMP search, Levenshtein, LCS, Jaccard & word freq | `kmp_search`, `levenshtein`, `lcs_len`, `jaccard_bigrams`, `rle_str_encode`, `word_freq` |

### Parsing, Text & Paths
| Library | Purpose | Key Exports |
| :--- | :--- | :--- |
| [`csvaz`](csvaz/) | RFC-4180 CSV & TSV parser/encoder | `CsvRow`, `parse_csv`, `parse_tsv`, `parse_csv_line`, `encode_csv_row`, `csv_column` |
| [`cfgaz`](cfgaz/) | INI & `.env` configuration parser | `CfgEntry`, `parse_ini`, `parse_dotenv`, `cfg_get`, `parse_bool_str` |
| [`strx`](strx/) | String padding, slugify, camel/snake & joining | `repeat_str`, `reverse_str`, `pad_left`, `slugify`, `camel_to_snake`, `snake_to_camel`, `count_substr`, `join_str` |
| [`pathaz`](pathaz/) | Cross-platform paths & URL percent-encoding | `path_normalize`, `path_join`, `path_basename`, `path_dirname`, `path_ext`, `url_encode`, `url_decode` |

### Hashing, Encoding & Compression
| Library | Purpose | Key Exports |
| :--- | :--- | :--- |
| [`hashaz`](hashaz/) | FNV-1a, DJB2, Adler-32, IEEE CRC-32 & BloomFilter | `fnv1a_32`, `fnv1a_64`, `adler32`, `crc32`, `hex_u32`, `BloomFilter` |
| [`codecaz`](codecaz/) | Hex, RFC-4648 Base64, ROT13 & XOR cipher | `hex_encode`, `hex_decode`, `base64_encode`, `base64_decode`, `rot13`, `xor_cipher` |
| [`compressaz`](compressaz/) | Byte RLE, Burrows-Wheeler Transform & Move-To-Front | `rle_compress`, `rle_decompress`, `bwt_transform`, `bwt_inverse`, `mtf_encode`, `mtf_decode` |

### Calendar, Finance, Geometry & CLI UX
| Library | Purpose | Key Exports |
| :--- | :--- | :--- |
| [`dateaz`](dateaz/) | ISO-8601 calendar math, leap years & weekdays | `Date`, `is_leap_year`, `date_to_epoch_days`, `epoch_days_to_date`, `day_of_week`, `add_days`, `parse_iso` |
| [`finaz`](finaz/) | Compound interest, NPV, IRR, loans, Sharpe & drawdown | `compound_interest`, `npv`, `irr`, `pmt_loan`, `cagr`, `sharpe_ratio`, `max_drawdown` |
| [`geoaz`](geoaz/) | 2D geometry, convex hull, polygon area & Haversine | `Pt2`, `polygon_area`, `point_in_polygon`, `segments_intersect`, `convex_hull`, `haversine_km` |
| [`termaz`](termaz/) | ANSI colors, progress bars, human formatters & flags | `ansi_green`, `ansi_strip`, `progress_bar`, `format_bytes_human`, `format_duration_ms`, `flag_value`, `render_box` |
