# GeneScope (`v1.0.0`) — Chương trình Giải mã Gene & Tin Sinh Học Lâm Sàng bằng Astez (`.az`)

**GeneScope** là một ứng dụng CLI hoàn chỉnh viết **100% bằng Astez** (sử dụng hệ thư viện [`bioaz`](../../libs/bioaz/), `textalg`, `csvaz`, `hashaz`, `termaz`), chạy được cả trên **Register VM** (`vyloz run`) lẫn biên dịch ra **file thực thi Native AOT độc lập** (`genescope.exe` / `genescope`).

## Tính năng chính

1. **Giải mã Gene & 6 Khung Đọc (`decode`, `analyze`)**:
   - Chuẩn hóa chuỗi DNA/RNA thô (tự lọc khoảng trắng, chuyển `U -> T`), phiên mã `mRNA`, tạo mạch bổ sung ngược `3'-5'`.
   - Tìm toàn bộ ORF trên cả **6 khung đọc (`+F1..+F3`, `-F1..-F3`)**, dịch mã protein chuẩn.
   - Tính đặc tính lý-sinh protein: khối lượng phân tử chính xác (**Da / kDa**, trừ liên kết peptide), chỉ số **GRAVY (Kyte-Doolittle)**, điện tích ròng tại **pH 7.4**, phân loại nhóm axit amin & thống kê Codon Usage.
   - Tính GC%, AT%, **Shannon Entropy**, nhiệt độ nóng chảy $T_m$, chữ ký **CRC32**.
2. **So sánh & Chú giải Đột biến Lâm sàng (`compare`)**:
   - Bắt cặp cục bộ **Smith-Waterman**, hiển thị alignment trực quan (`|` khớp, `:` transition, `.` transversion), tính tỉ lệ **Ti/Tv**.
   - Tự định vị khung đọc mã hóa để phân loại chính xác từng SNP: **`NONSENSE` (`HIGH`)**, **`START_LOST` / `STOP_LOST` (`HIGH`)**, **`MISSENSE` (`MODERATE`)**, **`SYNONYMOUS` (`LOW`)**, kèm ký hiệu chuẩn **HGVS protein** (ví dụ `p.Glu7Val` — đột biến Hồng cầu hình liềm trên gene HBB) và biến đổi hóa sinh (`Acidic -> Hydrophobic`).
3. **FASTQ Streaming QC & Cắt tỉa chất lượng (`qc`)**:
   - Đọc stream theo từng dòng (không ngốn RAM), tính phân bố **Phred Q20 / Q30**, cắt tỉa đầu `3'` chất lượng kém (`--trim-out`), lọc read yếu.
4. **Phổ K-mer 2-bit Canonical (`kmer`) & Quét Motif (`motif`)**:
   - Đếm k-mer mã hóa 2-bit trên cả FASTA và FASTQ, giải mã top k-mer phổ biến nhất.
   - Quét vị trí cắt enzym hạn chế (`EcoRI`, `BamHI`, `HindIII`, `NotI`, `XhoI`, `PstI`, `SacI`, `SalI`), promoter (`TATA-box`), `Poly-A`, `Shine-Dalgarno`, `Kozak` hoặc motif tùy chọn (`--pattern`).
5. **Xuất Báo cáo Đa định dạng & Chế độ Tương tác (`demo`, `interactive`)**:
   - Xuất đồng thời báo cáo **HTML Dark-Mode** (`--html`), **JSON** (`--json`), **CSV** (`--csv`) và giao diện tương tác dòng lệnh (`interactive`).

## Cách chạy nhanh

Từ thư mục gốc của repo Astez:

```bash
# Chạy demo đầy đủ (HBB Sickle-Cell, TP53, SARS-CoV-2 Spike, FASTQ QC, K-mer)
vyloz run apps/genescope/src/main.az demo

# Xuất luôn báo cáo HTML + JSON + CSV
vyloz run apps/genescope/src/main.az demo --html report.html --json report.json --csv variants.csv

# Chạy giao diện Web tương tác (GeneScope Live Studio)
vyloz run apps/genescope/src/web.az
# Sau đó mở trình duyệt tại http://127.0.0.1:8765

# Chạy bộ test của GeneScope (VM + Native AOT)
vyloz test --both apps/genescope/tests/genescope_test.az
```

## Biên dịch thành chương trình native độc lập (`genescope.exe`)

```bash
vyloz build --release apps/genescope/src/main.az -o genescope
./genescope --help
./genescope demo --html report.html
./genescope decode ATGGTGCATCTGACTCCTGAGGAGAAGTCTGCCGTTACTGCCCTGTGGGGCAAGGTGAACTAA
./genescope compare apps/genescope/data/ref_gene.fasta apps/genescope/data/patient_sample.fasta
./genescope qc apps/genescope/data/sample_reads.fastq --min-q 20 --trim-out clean.fastq
./genescope kmer apps/genescope/data/ref_gene.fasta -k 9 --top 8
```
