import math
import os
import time

CODON_TABLE = "KNKNTTTTRSRSIIMIQHQHPPPPRRRRLLLLEDEDAAAAGGGGVVVV*Y*YSSSS*CWCLFLF"


def base_to_2bit(b: int) -> int:
    if b == 65 or b == 97:
        return 0
    if b == 67 or b == 99:
        return 1
    if b == 71 or b == 103:
        return 2
    if b == 84 or b == 116 or b == 85 or b == 117:
        return 3
    return -1


def complement_byte(b: int) -> int:
    if b == 65:
        return 84
    if b == 84:
        return 65
    if b == 67:
        return 71
    if b == 71:
        return 67
    return b


def reverse_complement(seq: str) -> str:
    data = seq.encode("ascii")
    out = bytearray(len(data))
    for i, b in enumerate(reversed(data)):
        out[i] = complement_byte(b)
    return out.decode("ascii")


def gc_content(seq: str) -> float:
    data = seq.encode("ascii")
    gc = 0
    valid = 0
    for b in data:
        if b == 67 or b == 99 or b == 71 or b == 103:
            gc += 1
            valid += 1
        elif b == 65 or b == 97 or b == 84 or b == 116 or b == 85 or b == 117:
            valid += 1
    return (gc * 100.0 / valid) if valid > 0 else 0.0


def shannon_entropy(seq: str) -> float:
    data = seq.encode("ascii")
    counts = [0, 0, 0, 0]
    for b in data:
        c = base_to_2bit(b)
        if c >= 0:
            counts[c] += 1
    tot = sum(counts)
    if tot <= 0:
        return 0.0
    h = 0.0
    for c in counts:
        if c > 0:
            p = c / tot
            h -= p * math.log2(p)
    return h


def translate_codon_bytes(b0: int, b1: int, b2: int) -> int:
    c0 = base_to_2bit(b0)
    c1 = base_to_2bit(b1)
    c2 = base_to_2bit(b2)
    if c0 < 0 or c1 < 0 or c2 < 0:
        return 88
    idx = (c0 << 4) | (c1 << 2) | c2
    return ord(CODON_TABLE[idx])


def scan_strand_orfs(seq: str, strand: int, min_aa: int, out: list):
    data = seq.encode("ascii")
    n = len(data)
    for frame in range(3):
        pos = frame
        in_orf = False
        orf_start = 0
        aa_buf = bytearray()
        while pos + 3 <= n:
            aa = translate_codon_bytes(data[pos], data[pos + 1], data[pos + 2])
            if not in_orf:
                if aa == 77:
                    in_orf = True
                    orf_start = pos
                    aa_buf.clear()
                    aa_buf.append(aa)
            else:
                if aa == 42:
                    if len(aa_buf) >= min_aa:
                        out.append((orf_start, pos + 3, frame + 1, strand, len(aa_buf), aa_buf.decode("ascii")))
                    in_orf = False
                    aa_buf.clear()
                else:
                    aa_buf.append(aa)
            pos += 3


def find_orfs(dna: str, min_aa: int = 20) -> list:
    out = []
    scan_strand_orfs(dna, 1, min_aa, out)
    scan_strand_orfs(reverse_complement(dna), -1, min_aa, out)
    return out


def stream_fastq_qc(path: str, min_mean_q: float = 20.0):
    total_reads = 0
    passed_reads = 0
    total_bases = 0
    gc_bases = 0
    q20_bases = 0
    q30_bases = 0
    total_phred_sum = 0

    with open(path, "r", encoding="ascii") as f:
        while True:
            header = f.readline()
            if not header:
                break
            seq = f.readline().rstrip("\r\n")
            plus = f.readline()
            qual = f.readline().rstrip("\r\n")
            if not seq or not plus or not qual:
                break
            limit = min(len(seq), len(qual))
            s_bytes = seq.encode("ascii")
            q_bytes = qual.encode("ascii")
            r_gc = 0
            r_qsum = 0
            r_q20 = 0
            r_q30 = 0
            for i in range(limit):
                b = s_bytes[i]
                if b == 67 or b == 99 or b == 71 or b == 103:
                    r_gc += 1
                q = q_bytes[i] - 33
                r_qsum += q
                if q >= 20:
                    r_q20 += 1
                if q >= 30:
                    r_q30 += 1
            total_reads += 1
            total_bases += limit
            gc_bases += r_gc
            q20_bases += r_q20
            q30_bases += r_q30
            total_phred_sum += r_qsum
            if limit > 0 and (r_qsum / limit) >= min_mean_q:
                passed_reads += 1

    mean_p = (total_phred_sum / total_bases) if total_bases > 0 else 0.0
    return total_reads, passed_reads, total_bases, gc_bases, q20_bases, q30_bases, mean_p


def count_kmers_canonical(seq: str, k: int) -> dict:
    counts = {}
    data = seq.encode("ascii")
    mask = (1 << (2 * k)) - 1
    rev_shift = 2 * (k - 1)
    fwd = 0
    rev = 0
    valid_run = 0
    for b in data:
        code = base_to_2bit(b)
        if code < 0:
            fwd = 0
            rev = 0
            valid_run = 0
            continue
        fwd = ((fwd << 2) | code) & mask
        rev = (rev >> 2) | ((code ^ 3) << rev_shift)
        valid_run += 1
        if valid_run >= k:
            canon = fwd if fwd < rev else rev
            counts[canon] = counts.get(canon, 0) + 1
    return counts


def smith_waterman(query: str, target: str, match_score: int = 2, mismatch: int = -1, gap: int = -2):
    qb_arr = query.encode("ascii")
    tb_arr = target.encode("ascii")
    n = len(qb_arr)
    m = len(tb_arr)
    prev = [0] * (m + 1)
    curr = [0] * (m + 1)
    best_score = 0
    for i in range(1, n + 1):
        qb = qb_arr[i - 1]
        curr[0] = 0
        for j in range(1, m + 1):
            tb = tb_arr[j - 1]
            sub = match_score if qb == tb else mismatch
            diag = prev[j - 1] + sub
            up = prev[j] + gap
            left = curr[j - 1] + gap
            best = 0
            if diag > best:
                best = diag
            if up > best:
                best = up
            if left > best:
                best = left
            curr[j] = best
            if best > best_score:
                best_score = best
        prev, curr = curr, prev
    return best_score


def call_snps(reference: str, sample: str):
    rb_arr = reference.encode("ascii")
    sb_arr = sample.encode("ascii")
    limit = min(len(rb_arr), len(sb_arr))
    snps = []
    for i in range(limit):
        rb = rb_arr[i]
        sb = sb_arr[i]
        if rb != sb and rb != 78 and sb != 78:
            is_ti = (
                (rb == 65 and sb == 71)
                or (rb == 71 and sb == 65)
                or (rb == 67 and sb == 84)
                or (rb == 84 and sb == 67)
            )
            snps.append((i, rb, sb, is_ti))
    return snps


def base_byte(code: int) -> int:
    return (65, 67, 71, 84)[code]


def generate_fastq(path: str, n_reads: int, read_len: int):
    seed = 42
    buf = bytearray()
    for r in range(n_reads):
        buf.extend(f"@r_{r}\n".encode("ascii"))
        for _ in range(read_len):
            seed = (seed * 1103515245 + 12345) & 2147483647
            buf.append(base_byte((seed >> 16) & 3))
        buf.extend(b"\n+\n")
        for p in range(read_len):
            seed = (seed * 1103515245 + 12345) & 2147483647
            q = 38 - (p // 12) - ((seed >> 16) & 7)
            if q < 12:
                q = 12
            if q > 41:
                q = 41
            buf.append(q + 33)
        buf.append(10)
    with open(path, "wb") as f:
        f.write(buf)


def generate_genome(length: int) -> str:
    seed = 1337
    buf = bytearray(length)
    for i in range(length):
        seed = (seed * 1103515245 + 12345) & 2147483647
        buf[i] = base_byte((seed >> 16) & 3)

    for g in range(40):
        start = 500 + g * 2800
        if start + 400 < length:
            buf[start] = 65
            buf[start + 1] = 84
            buf[start + 2] = 71
            n_codons = 70 + (g % 30)
            pos = start + 3
            for _ in range(n_codons):
                seed = (seed * 1103515245 + 12345) & 2147483647
                c0 = (seed >> 16) & 3
                seed = (seed * 1103515245 + 12345) & 2147483647
                c1 = (seed >> 16) & 3
                seed = (seed * 1103515245 + 12345) & 2147483647
                c2 = (seed >> 16) & 3
                if c0 == 3 and (c1 == 0 or c1 == 2) and (c2 == 0 or c2 == 2):
                    c2 = 1
                buf[pos] = base_byte(c0)
                buf[pos + 1] = base_byte(c1)
                buf[pos + 2] = base_byte(c2)
                pos += 3
            buf[pos] = 84
            buf[pos + 1] = 65
            buf[pos + 2] = 65

    for g in range(20):
        start = 1800 + g * 5500
        if start + 350 < length:
            buf[start] = 84
            buf[start + 1] = 84
            buf[start + 2] = 65
            n_codons = 50 + (g % 20)
            pos = start + 3
            for _ in range(n_codons):
                seed = (seed * 1103515245 + 12345) & 2147483647
                c0 = (seed >> 16) & 3
                seed = (seed * 1103515245 + 12345) & 2147483647
                c1 = (seed >> 16) & 3
                seed = (seed * 1103515245 + 12345) & 2147483647
                c2 = (seed >> 16) & 3
                if c2 == 0 and (c1 == 3 or c1 == 1) and (c0 == 3 or c0 == 1):
                    c0 = 2
                buf[pos] = base_byte(c0)
                buf[pos + 1] = base_byte(c1)
                buf[pos + 2] = base_byte(c2)
                pos += 3
            buf[pos] = 67
            buf[pos + 1] = 65
            buf[pos + 2] = 84

    return buf.decode("ascii")


def generate_exon_and_reads(n_reads: int):
    seed = 9001
    rbuf = bytearray(250)
    for i in range(250):
        seed = (seed * 1103515245 + 12345) & 2147483647
        rbuf[i] = base_byte((seed >> 16) & 3)
    ref_exon = rbuf.decode("ascii")
    reads = []
    for r in range(n_reads):
        qbuf = bytearray(rbuf[20:140])
        for m in range(4):
            pos = (r * 17 + m * 29) % 120
            cur = qbuf[pos]
            qbuf[pos] = 71 if cur == 65 else (84 if cur == 67 else (65 if cur == 71 else 67))
        reads.append(qbuf.decode("ascii"))
    return ref_exon, reads


def main():
    fq_path = "bioaz_bench_reads_tmp.fastq"
    generate_fastq(fq_path, 10000, 150)
    genome = generate_genome(120000)
    ref_exon, mut_reads = generate_exon_and_reads(100)
    ref_window = ref_exon[20:140]

    print("=== Bioaz Complex Gene-Decoding Benchmark (Python 3.13) ===")
    t_total0 = time.perf_counter()

    t1 = time.perf_counter()
    total_reads, passed_reads, _, gc_bases, _, q30_bases, mean_q = stream_fastq_qc(fq_path, 20.0)
    dt1 = (time.perf_counter() - t1) * 1000.0

    t2 = time.perf_counter()
    orfs = find_orfs(genome, 45)
    total_aa = sum(o[4] for o in orfs)
    longest_aa = max((o[4] for o in orfs), default=0)
    gc_pct = gc_content(genome)
    entropy = shannon_entropy(genome)
    dt2 = (time.perf_counter() - t2) * 1000.0

    t3 = time.perf_counter()
    kmers = count_kmers_canonical(genome, 21)
    max_kmer_freq = max(kmers.values()) if kmers else 0
    dt3 = (time.perf_counter() - t3) * 1000.0

    t4 = time.perf_counter()
    total_sw_score = 0
    total_snps = 0
    ti_cnt = 0
    tv_cnt = 0
    for rd in mut_reads:
        total_sw_score += smith_waterman(rd, ref_exon)
        snps = call_snps(ref_window, rd)
        total_snps += len(snps)
        for s in snps:
            if s[3]:
                ti_cnt += 1
            else:
                tv_cnt += 1
    dt4 = (time.perf_counter() - t4) * 1000.0

    dt_total = (time.perf_counter() - t_total0) * 1000.0

    print(
        f"Stage 1 [FASTQ QC 1.5M bp]: reads={total_reads} passed={passed_reads} "
        f"gc_bases={gc_bases} q30={q30_bases} mean_q={mean_q:.6g} | {dt1:.2f} ms"
    )
    print(
        f"Stage 2 [6-Frame ORFs 120kb]: orfs={len(orfs)} total_aa={total_aa} "
        f"longest_aa={longest_aa} gc={gc_pct:.6g} H={entropy:.6g} | {dt2:.2f} ms"
    )
    print(f"Stage 3 [21-mer 2-bit 120kb]: unique={len(kmers)} max_freq={max_kmer_freq} | {dt3:.2f} ms")
    print(
        f"Stage 4 [100x SW + SNPs]: sw_score={total_sw_score} snps={total_snps} "
        f"ti={ti_cnt} tv={tv_cnt} | {dt4:.2f} ms"
    )
    print(f"TOTAL (Stages 1-4): {dt_total:.2f} ms")

    if os.path.exists(fq_path):
        os.remove(fq_path)


if __name__ == "__main__":
    main()
