import type { DuplicateGroup, DuplicateMember, LibraryItem } from '../library-view.svelte';
import { formatBytesBinary, formatDurationOrDash } from '../format-media';

export type FactorTone = 'neutral' | 'ok' | 'warn' | 'err' | 'accent';

export interface QualityBadge {
  label: string;
  tone: FactorTone;
  detail?: string;
}

export interface MemberScore {
  fileKey: string;
  score: number;
  wins: number;
  isBackendKeep: boolean;
  isQualityLeader: boolean;
  isRecommendedKeep: boolean;
  badges: QualityBadge[];
  codecLabel: string;
  codecTier: number;
  pixels: number;
}

export interface GroupQualityReport {
  anchorKey: string;
  leaderKey: string;
  hasBackendKeep: boolean;
  leaderDiffersFromBackendKeep: boolean;
  byKey: Record<string, MemberScore>;
  summaryReasons: string[];
  hasDifferences: boolean;
}

export interface ComparisonDeltaRow {
  key: string;
  label: string;
  leftText: string;
  rightText: string;
  deltaText: string;
  deltaTone: FactorTone;
  winner: 'left' | 'right' | 'tie';
  leftSub?: string;
  rightSub?: string;
  deltaTitle?: string;
}

export interface ComparisonMatrixReport {
  rows: ComparisonDeltaRow[];
  diffCount: number;
  headline: string;
}

interface CodecInfo {
  canonical: string;
  label: string;
  tier: number;
  badgeLabel: string | null;
}

function classifyCodec(raw: string | null | undefined): CodecInfo {
  const cleaned = (raw ?? '').trim().toLowerCase();
  if (!cleaned) return { canonical: '', label: '—', tier: 0, badgeLabel: null };
  if (cleaned === 'av1' || cleaned === 'av01' || cleaned.includes('libaom')) {
    return { canonical: 'av1', label: 'AV1', tier: 5, badgeLabel: 'Modern codec' };
  }
  if (cleaned === 'hevc' || cleaned === 'h265' || cleaned === 'h.265' || cleaned === 'hvc1' || cleaned === 'hev1' || cleaned === 'x265') {
    return { canonical: 'hevc', label: 'HEVC', tier: 4, badgeLabel: 'Modern codec' };
  }
  if (cleaned.startsWith('prores')) {
    return { canonical: 'prores', label: 'ProRes', tier: 4, badgeLabel: 'Master codec' };
  }
  if (cleaned.startsWith('dnxhd') || cleaned.startsWith('dnxhr')) {
    return { canonical: 'dnxhr', label: 'DNxHR', tier: 4, badgeLabel: 'Master codec' };
  }
  if (cleaned === 'vp9' || cleaned === 'vp09') {
    return { canonical: 'vp9', label: 'VP9', tier: 3, badgeLabel: 'Efficient codec' };
  }
  if (cleaned === 'h264' || cleaned === 'h.264' || cleaned === 'avc' || cleaned === 'avc1' || cleaned === 'x264') {
    return { canonical: 'h264', label: 'H.264', tier: 2, badgeLabel: null };
  }
  if (cleaned === 'vp8' || cleaned === 'vp08') {
    return { canonical: 'vp8', label: 'VP8', tier: 1, badgeLabel: null };
  }
  if (cleaned === 'mpeg4' || cleaned === 'mp4v' || cleaned === 'divx' || cleaned === 'xvid') {
    return { canonical: 'mpeg4', label: 'MPEG-4', tier: 1, badgeLabel: null };
  }
  if (cleaned === 'mpeg2video' || cleaned === 'mpeg2') {
    return { canonical: 'mpeg2', label: 'MPEG-2', tier: 1, badgeLabel: null };
  }
  if (cleaned.startsWith('wmv')) {
    return { canonical: 'wmv', label: cleaned.toUpperCase(), tier: 1, badgeLabel: null };
  }
  if (cleaned === 'mjpeg') {
    return { canonical: 'mjpeg', label: 'MJPEG', tier: 1, badgeLabel: null };
  }
  return { canonical: cleaned, label: cleaned.toUpperCase(), tier: 0, badgeLabel: null };
}

function integrityRank(status: string | null | undefined): 'valid' | 'corrupted' | 'changed' | 'unverified' {
  const s = (status ?? '').trim().toLowerCase();
  if (s === 'valid' || s === 'ok' || s === 'verified') return 'valid';
  if (s === 'corrupted' || s === 'corrupt' || s === 'error' || s === 'failed') return 'corrupted';
  if (s === 'changed' || s === 'modified') return 'changed';
  return 'unverified';
}

function finitePos(value: number | null | undefined): number {
  return value != null && Number.isFinite(value) && value > 0 ? value : 0;
}

function pixelArea(item: LibraryItem): number {
  const w = finitePos(item.width);
  const h = finitePos(item.height);
  return w > 0 && h > 0 ? w * h : 0;
}

function resLabel(item: LibraryItem): string {
  const w = finitePos(item.width);
  const h = finitePos(item.height);
  if (!w || !h) return '—';
  return `${Math.round(w)}×${Math.round(h)}`;
}

function resTierHint(item: LibraryItem): string | undefined {
  const w = finitePos(item.width);
  const h = finitePos(item.height);
  const maxDim = Math.max(w, h);
  const minDim = Math.min(w, h);
  if (!maxDim) return undefined;
  if (minDim >= 2160 || maxDim >= 3840) return '4K';
  if (minDim >= 1440 || maxDim >= 2560) return '1440p';
  if (minDim >= 1080 || maxDim >= 1920) return '1080p';
  if (minDim >= 720 || maxDim >= 1280) return '720p';
  if (minDim >= 480) return `${Math.round(minDim)}p`;
  return undefined;
}

function hasAudioTrack(item: LibraryItem): boolean {
  return item.media_type === 'video' && Boolean((item.audio_codec ?? '').trim());
}

function formatKbps(bitrate: number | null | undefined): string {
  const br = finitePos(bitrate);
  if (!br) return '—';
  const kbps = br / 1000;
  if (kbps >= 1000) return `${(kbps / 1000).toFixed(kbps >= 10000 ? 1 : 2)} Mbps`;
  return `${Math.round(kbps)} kbps`;
}

function formatPctDelta(a: number, b: number): string {
  if (!a || !b) return '';
  const pct = ((a - b) / b) * 100;
  if (Math.abs(pct) < 1) return '';
  const abs = Math.abs(pct);
  const rounded = abs >= 10 ? Math.round(abs).toString() : abs.toFixed(1);
  return `${pct > 0 ? '+' : '−'}${rounded}%`;
}

function normalizeExt(item: LibraryItem): string {
  const ext = (item.extension ?? '').trim().toLowerCase().replace(/^\./, '');
  if (ext) return `.${ext}`;
  const dot = item.filename.lastIndexOf('.');
  return dot > 0 && dot < item.filename.length - 1 ? item.filename.slice(dot).toLowerCase() : '';
}

function scoreBaseMember(member: DuplicateMember): {
  score: number;
  codec: CodecInfo;
  pixels: number;
  duration: number;
  bitrate: number;
  size: number;
  tagsCount: number;
  integrity: ReturnType<typeof integrityRank>;
  hasAudio: boolean;
} {
  const item = member.entry;
  const codec = classifyCodec(item.video_codec);
  const pixels = pixelArea(item);
  const duration = finitePos(item.duration_secs);
  const bitrate = finitePos(item.bitrate);
  const size = finitePos(item.size_bytes);
  const tagsCount = item.tags?.length ?? 0;
  const integrity = integrityRank(item.integrity_status);
  const hasAudio = hasAudioTrack(item);

  let score = 0;
  score += item.is_online ? 1000 : -1000;
  if (integrity === 'valid') score += 500;
  else if (integrity === 'corrupted') score -= 1000;
  else if (integrity === 'changed') score -= 150;
  if (!member.relationship_note) score += 200;
  score += Math.min(60, tagsCount * 15);

  return { score, codec, pixels, duration, bitrate, size, tagsCount, integrity, hasAudio };
}

export function scoreDuplicateMembers(group: DuplicateGroup): GroupQualityReport {
  const members = group.members;
  if (!members.length) {
    return {
      anchorKey: '',
      leaderKey: '',
      hasBackendKeep: false,
      leaderDiffersFromBackendKeep: false,
      byKey: {},
      summaryReasons: [],
      hasDifferences: false,
    };
  }

  const stats = members.map((m) => ({ member: m, ...scoreBaseMember(m) }));
  const maxPixels = Math.max(...stats.map((s) => s.pixels));
  const minPixels = Math.min(...stats.map((s) => s.pixels));
  const pixelsDiffer = maxPixels > 0 && maxPixels > minPixels;

  const maxDuration = Math.max(...stats.map((s) => s.duration));
  const minDuration = Math.min(...stats.map((s) => s.duration));
  const durationsDiffer = maxDuration > 0 && maxDuration - minDuration >= 0.5;

  const maxBitrate = Math.max(...stats.map((s) => s.bitrate));
  const minBitrate = Math.min(...stats.map((s) => s.bitrate));
  const bitratesDiffer = maxBitrate > 0 && (minBitrate === 0 || (maxBitrate - minBitrate) / minBitrate >= 0.05);

  const maxSize = Math.max(...stats.map((s) => s.size));
  const minSize = Math.min(...stats.map((s) => s.size));
  const sizesDiffer = maxSize > 0 && (minSize === 0 || (maxSize - minSize) / minSize >= 0.01);

  const maxCodecTier = Math.max(...stats.map((s) => s.codec.tier));
  const minCodecTier = Math.min(...stats.map((s) => s.codec.tier));
  const codecTiersDiffer = maxCodecTier > 0 && maxCodecTier > minCodecTier;

  const maxTags = Math.max(...stats.map((s) => s.tagsCount));
  const minTags = Math.min(...stats.map((s) => s.tagsCount));
  const tagsDiffer = maxTags > minTags;

  const videoStats = stats.filter((s) => s.member.entry.media_type === 'video');
  const audioDiffers = videoStats.length > 1 && videoStats.some((s) => s.hasAudio) && videoStats.some((s) => !s.hasAudio);

  const integrityDiffers = new Set(stats.map((s) => s.integrity)).size > 1;
  const onlineDiffers = new Set(stats.map((s) => s.member.entry.is_online)).size > 1;
  const primaryDiffers = new Set(stats.map((s) => Boolean(s.member.relationship_note))).size > 1;

  const hasDifferences = pixelsDiffer || durationsDiffer || bitratesDiffer || sizesDiffer
    || codecTiersDiffer || tagsDiffer || audioDiffers || integrityDiffers || onlineDiffers || primaryDiffers;

  const scored = stats.map((s) => {
    let score = s.score;
    const badges: QualityBadge[] = [];
    let wins = 0;

    if (pixelsDiffer) {
      if (maxPixels > 0) score += Math.round((s.pixels / maxPixels) * 180);
      if (s.pixels === maxPixels) {
        wins++;
        badges.push({ label: 'Highest res', tone: 'ok', detail: resLabel(s.member.entry) });
      }
    }
    if (durationsDiffer) {
      if (maxDuration > 0) score += Math.round((s.duration / maxDuration) * 120);
      if (s.duration === maxDuration) {
        wins++;
        badges.push({ label: 'Longest', tone: 'ok', detail: formatDurationOrDash(s.duration) });
      }
    }
    if (codecTiersDiffer) {
      score += Math.round(((s.codec.tier - minCodecTier) / Math.max(1, maxCodecTier - minCodecTier)) * 70);
      if (s.codec.tier === maxCodecTier && s.codec.badgeLabel) {
        wins++;
        badges.push({ label: s.codec.badgeLabel, tone: 'ok', detail: s.codec.label });
      }
    }
    if (audioDiffers && s.member.entry.media_type === 'video') {
      if (s.hasAudio) {
        score += 80;
        wins++;
        badges.push({ label: 'Has audio', tone: 'ok', detail: s.member.entry.audio_codec ?? undefined });
      } else {
        badges.push({ label: 'No audio', tone: 'warn', detail: 'Missing audio track present on another copy' });
      }
    }
    if (bitratesDiffer) {
      if (maxBitrate > 0) score += Math.round((s.bitrate / maxBitrate) * 60);
      if (s.bitrate === maxBitrate) {
        wins++;
        badges.push({ label: 'Highest bitrate', tone: 'neutral', detail: formatKbps(s.bitrate) });
      }
    }
    if (sizesDiffer) {
      if (maxSize > 0) score += Math.round((s.size / maxSize) * 30);
      if (s.size === maxSize) {
        wins++;
        badges.push({ label: 'Largest', tone: 'neutral', detail: formatBytesBinary(s.size) });
      }
    }
    if (tagsDiffer && s.tagsCount === maxTags) {
      wins++;
      badges.push({ label: 'Most tags', tone: 'neutral', detail: `${s.tagsCount} tag${s.tagsCount === 1 ? '' : 's'}` });
    }

    // Problem flags are surfaced first so users never miss a bad copy.
    const problemBadges: QualityBadge[] = [];
    if (!s.member.entry.is_online) {
      problemBadges.push({ label: 'Offline', tone: 'warn', detail: 'Volume disconnected' });
    }
    if (s.integrity === 'corrupted') {
      problemBadges.push({ label: 'Corrupted', tone: 'err', detail: 'Integrity check reported corruption' });
    } else if (s.integrity === 'changed') {
      problemBadges.push({ label: 'Changed', tone: 'warn', detail: 'File changed since last check' });
    }
    const existingWarn = badges.filter((b) => b.tone === 'warn' || b.tone === 'err');
    const positive = badges.filter((b) => b.tone !== 'warn' && b.tone !== 'err');
    const finalBadges = [...problemBadges, ...existingWarn, ...positive];

    if (!finalBadges.length) {
      if (s.integrity === 'valid' && !s.member.relationship_note) {
        finalBadges.push({ label: 'Verified', tone: 'ok' });
      } else if (!s.member.relationship_note && primaryDiffers) {
        finalBadges.push({ label: 'Primary copy', tone: 'neutral' });
      }
    }

    return {
      member: s.member,
      score,
      wins,
      badges: finalBadges,
      codecLabel: s.codec.label,
      codecTier: s.codec.tier,
      pixels: s.pixels,
      integrity: s.integrity,
    };
  });

  const ranked = [...scored].sort(
    (a, b) => b.score - a.score || a.member.entry.file_key.localeCompare(b.member.entry.file_key),
  );
  const leaderKey = ranked[0].member.entry.file_key;
  const backendKeep = members.find((m) => m.suggested_keep) ?? null;
  const anchorKey = backendKeep?.entry.file_key ?? leaderKey;

  const byKey: Record<string, MemberScore> = {};
  for (const s of scored) {
    const fileKey = s.member.entry.file_key;
    byKey[fileKey] = {
      fileKey,
      score: s.score,
      wins: s.wins,
      isBackendKeep: Boolean(s.member.suggested_keep),
      isQualityLeader: fileKey === leaderKey,
      isRecommendedKeep: fileKey === anchorKey,
      badges: s.badges,
      codecLabel: s.codecLabel,
      codecTier: s.codecTier,
      pixels: s.pixels,
    };
  }

  const anchor = scored.find((s) => s.member.entry.file_key === anchorKey) ?? ranked[0];
  const summaryReasons: string[] = [];
  if (anchor.member.entry.is_online && onlineDiffers) summaryReasons.push('Online');
  if (anchor.integrity === 'valid' && (integrityDiffers || !hasDifferences)) summaryReasons.push('Verified');
  if (!anchor.member.relationship_note && (primaryDiffers || group.match_kind === 'exact')) {
    summaryReasons.push('Primary copy');
  }
  for (const b of anchor.badges) {
    if ((b.tone === 'ok' || b.tone === 'neutral') && !summaryReasons.includes(b.label)) {
      summaryReasons.push(b.label);
    }
    if (summaryReasons.length >= 4) break;
  }
  if (!summaryReasons.length && group.match_kind === 'exact') {
    summaryReasons.push('Identical bytes');
  }

  return {
    anchorKey,
    leaderKey,
    hasBackendKeep: backendKeep !== null,
    leaderDiffersFromBackendKeep: backendKeep !== null && backendKeep.entry.file_key !== leaderKey,
    byKey,
    summaryReasons: summaryReasons.slice(0, 4),
    hasDifferences,
  };
}

export function buildComparisonMatrix(left: LibraryItem, right: LibraryItem): ComparisonMatrixReport {
  const rows: ComparisonDeltaRow[] = [];

  // 1. File size (neutral — larger is not automatically better across codecs)
  const leftSize = finitePos(left.size_bytes);
  const rightSize = finitePos(right.size_bytes);
  if (leftSize > 0 || rightSize > 0) {
    const diff = leftSize - rightSize;
    let deltaText = 'Same';
    let deltaTitle = 'Both copies use the same number of bytes';
    if (leftSize > 0 && rightSize > 0 && Math.abs(diff) > 0) {
      const pct = formatPctDelta(Math.max(leftSize, rightSize), Math.min(leftSize, rightSize));
      const larger = diff > 0 ? 'A' : 'B';
      deltaText = pct
        ? `${larger} ${pct} (${formatBytesBinary(Math.abs(diff))})`
        : `${larger} +${formatBytesBinary(Math.abs(diff))}`;
      deltaTitle = `${larger} is larger by ${formatBytesBinary(Math.abs(diff))}`;
    } else if (leftSize !== rightSize) {
      deltaText = leftSize > rightSize ? 'A only' : 'B only';
    }
    rows.push({
      key: 'size',
      label: 'File size',
      leftText: leftSize > 0 ? formatBytesBinary(leftSize) : '—',
      rightText: rightSize > 0 ? formatBytesBinary(rightSize) : '—',
      deltaText,
      deltaTone: 'neutral',
      winner: 'tie',
      deltaTitle,
    });
  }

  // 2. Resolution
  const leftPx = pixelArea(left);
  const rightPx = pixelArea(right);
  if (leftPx > 0 || rightPx > 0) {
    let deltaText = 'Same';
    let winner: 'left' | 'right' | 'tie' = 'tie';
    let deltaTone: FactorTone = 'neutral';
    if (leftPx !== rightPx && leftPx > 0 && rightPx > 0) {
      const ratio = Math.max(leftPx, rightPx) / Math.min(leftPx, rightPx);
      winner = leftPx > rightPx ? 'left' : 'right';
      deltaTone = 'ok';
      deltaText = ratio >= 1.05
        ? `${winner === 'left' ? 'A' : 'B'} ${ratio.toFixed(ratio >= 2 ? 1 : 2)}× pixels`
        : `${winner === 'left' ? 'A' : 'B'} slightly higher`;
    } else if (leftPx !== rightPx) {
      winner = leftPx > rightPx ? 'left' : 'right';
      deltaTone = 'ok';
      deltaText = winner === 'left' ? 'A known' : 'B known';
    }
    rows.push({
      key: 'resolution',
      label: 'Resolution',
      leftText: resLabel(left),
      leftSub: resTierHint(left),
      rightText: resLabel(right),
      rightSub: resTierHint(right),
      deltaText,
      deltaTone,
      winner,
    });
  }

  // 3. Video codec
  const leftCodec = classifyCodec(left.video_codec);
  const rightCodec = classifyCodec(right.video_codec);
  if (leftCodec.canonical || rightCodec.canonical) {
    let deltaText = 'Same';
    let winner: 'left' | 'right' | 'tie' = 'tie';
    let deltaTone: FactorTone = 'neutral';
    if (leftCodec.canonical !== rightCodec.canonical) {
      if (leftCodec.tier > 0 && rightCodec.tier > 0 && leftCodec.tier !== rightCodec.tier) {
        winner = leftCodec.tier > rightCodec.tier ? 'left' : 'right';
        deltaTone = 'ok';
        const winCodec = winner === 'left' ? leftCodec : rightCodec;
        deltaText = winCodec.badgeLabel === 'Master codec'
          ? `${winner === 'left' ? 'A' : 'B'} master`
          : `${winner === 'left' ? 'A' : 'B'} more efficient`;
      } else {
        deltaText = 'Different';
      }
    }
    rows.push({
      key: 'codec',
      label: 'Codec',
      leftText: leftCodec.label,
      rightText: rightCodec.label,
      deltaText,
      deltaTone,
      winner,
    });
  }

  // 4. Audio (only for video pairs)
  if (left.media_type === 'video' || right.media_type === 'video') {
    const la = (left.audio_codec ?? '').trim();
    const ra = (right.audio_codec ?? '').trim();
    let deltaText = la.toLowerCase() === ra.toLowerCase() ? 'Same' : 'Different';
    let winner: 'left' | 'right' | 'tie' = 'tie';
    let deltaTone: FactorTone = 'neutral';
    if (la && !ra) {
      winner = 'left';
      deltaText = 'B missing audio';
      deltaTone = 'warn';
    } else if (!la && ra) {
      winner = 'right';
      deltaText = 'A missing audio';
      deltaTone = 'warn';
    }
    rows.push({
      key: 'audio',
      label: 'Audio',
      leftText: la ? la.toUpperCase() : 'No audio',
      rightText: ra ? ra.toUpperCase() : 'No audio',
      deltaText,
      deltaTone,
      winner,
    });
  }

  // 5. Duration
  const ld = finitePos(left.duration_secs);
  const rd = finitePos(right.duration_secs);
  if (ld > 0 || rd > 0) {
    const diff = ld - rd;
    let deltaText = 'Same';
    let winner: 'left' | 'right' | 'tie' = 'tie';
    let deltaTone: FactorTone = 'neutral';
    if (ld > 0 && rd > 0 && Math.abs(diff) >= 0.5) {
      winner = diff > 0 ? 'left' : 'right';
      deltaTone = 'ok';
      deltaText = `${winner === 'left' ? 'A' : 'B'} +${Math.abs(diff).toFixed(1)}s`;
    }
    rows.push({
      key: 'duration',
      label: 'Duration',
      leftText: formatDurationOrDash(ld || null),
      rightText: formatDurationOrDash(rd || null),
      deltaText,
      deltaTone,
      winner,
    });
  }

  // 6. Bitrate (only claim "higher" winner when codec matches; otherwise neutral)
  const lb = finitePos(left.bitrate);
  const rb = finitePos(right.bitrate);
  if (lb > 0 || rb > 0) {
    const sameCodec = leftCodec.canonical !== '' && leftCodec.canonical === rightCodec.canonical;
    let deltaText = 'Same';
    let winner: 'left' | 'right' | 'tie' = 'tie';
    let deltaTone: FactorTone = 'neutral';
    let deltaTitle: string | undefined;
    if (lb > 0 && rb > 0) {
      const pct = formatPctDelta(Math.max(lb, rb), Math.min(lb, rb));
      if (pct) {
        const higher = lb > rb ? 'left' : 'right';
        deltaText = `${higher === 'left' ? 'A' : 'B'} ${pct}`;
        if (sameCodec) {
          winner = higher;
          deltaTone = 'ok';
        } else {
          deltaTitle = 'Codecs differ — bitrate alone does not decide visual quality';
        }
      }
    }
    rows.push({
      key: 'bitrate',
      label: 'Bitrate',
      leftText: formatKbps(lb || null),
      rightText: formatKbps(rb || null),
      deltaText,
      deltaTone,
      winner,
      deltaTitle,
    });
  }

  // 7. Integrity
  const li = integrityRank(left.integrity_status);
  const ri = integrityRank(right.integrity_status);
  let intDelta = 'Same';
  let intWinner: 'left' | 'right' | 'tie' = 'tie';
  let intTone: FactorTone = 'neutral';
  if (li !== ri) {
    if (li === 'valid' && ri !== 'valid') {
      intWinner = 'left';
      intDelta = 'A verified';
      intTone = ri === 'corrupted' ? 'err' : 'ok';
    } else if (ri === 'valid' && li !== 'valid') {
      intWinner = 'right';
      intDelta = 'B verified';
      intTone = li === 'corrupted' ? 'err' : 'ok';
    } else {
      intDelta = 'Different';
      intTone = li === 'corrupted' || ri === 'corrupted' ? 'err' : 'warn';
    }
  } else if (li === 'corrupted') {
    intDelta = 'Both corrupted';
    intTone = 'err';
  }
  rows.push({
    key: 'integrity',
    label: 'Integrity',
    leftText: left.integrity_status || 'unverified',
    rightText: right.integrity_status || 'unverified',
    deltaText: intDelta,
    deltaTone: intTone,
    winner: intWinner,
  });

  // 8. Availability (only when at least one is offline)
  if (!left.is_online || !right.is_online) {
    let winner: 'left' | 'right' | 'tie' = 'tie';
    let deltaText = 'Both offline';
    if (left.is_online && !right.is_online) {
      winner = 'left';
      deltaText = 'B offline';
    } else if (!left.is_online && right.is_online) {
      winner = 'right';
      deltaText = 'A offline';
    }
    rows.push({
      key: 'online',
      label: 'Availability',
      leftText: left.is_online ? 'Online' : 'Offline',
      rightText: right.is_online ? 'Online' : 'Offline',
      deltaText,
      deltaTone: 'warn',
      winner,
    });
  }

  // 9. Container extension (only if different)
  const le = normalizeExt(left);
  const re = normalizeExt(right);
  if (le && re && le !== re) {
    rows.push({
      key: 'container',
      label: 'Container',
      leftText: le,
      rightText: re,
      deltaText: 'Different',
      deltaTone: 'neutral',
      winner: 'tie',
    });
  }

  // 10. Tags (only if either copy has tags)
  const lt = left.tags?.length ?? 0;
  const rt = right.tags?.length ?? 0;
  if (lt > 0 || rt > 0) {
    let deltaText = 'Same';
    let winner: 'left' | 'right' | 'tie' = 'tie';
    if (lt !== rt) {
      winner = lt > rt ? 'left' : 'right';
      deltaText = `${winner === 'left' ? 'A' : 'B'} +${Math.abs(lt - rt)}`;
    }
    rows.push({
      key: 'tags',
      label: 'Tags',
      leftText: `${lt} tag${lt === 1 ? '' : 's'}`,
      rightText: `${rt} tag${rt === 1 ? '' : 's'}`,
      deltaText,
      deltaTone: lt === rt ? 'neutral' : 'accent',
      winner,
    });
  }

  const diffCount = rows.filter((r) => r.deltaText !== 'Same' && r.deltaText !== 'Both offline' && r.deltaText !== 'Both corrupted').length;
  const headline = diffCount === 0
    ? 'Identical technical specs'
    : `${diffCount} attribute difference${diffCount === 1 ? '' : 's'}`;

  return { rows, diffCount, headline };
}

export function matchKindLabel(kind: string): string {
  switch (kind) {
    case 'exact': return 'Exact';
    case 'equivalent_stream': return 'Equivalent';
    case 'perceptual': return 'Perceptual';
    case 'partial_overlap': return 'Overlap';
    default: return kind.replace(/_/g, ' ');
  }
}
