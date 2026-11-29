export interface RepairAtom { truncated: boolean; box_type: string; size: number; }
export interface RepairDiagnosis {
  container_integrity: string;
  summary: string;
  ffprobe_readable: boolean;
  missing_moov_atom: boolean;
  truncated_mdat: boolean;
  decoder_errors: number;
  atoms: RepairAtom[];
}
export interface RepairResult {
  strategy_used: string;
  output_path: string;
  output_bytes: number;
  duration_secs: number | null;
  verified_decoded: boolean;
  partial_recovery: boolean;
  logs: string[];
}
export interface IntegrityHistory {
  checked_at: number;
  path: string;
  check_type: string;
  status: string;
  backup_copy_count: number;
  backup_warning: string | null;
  details: string | null;
}
export interface RepairViewState {
  diagnosis: RepairDiagnosis | null;
  result: RepairResult | null;
  history: IntegrityHistory[];
}

export const repairView = $state<RepairViewState>({ diagnosis: null, result: null, history: [] });

export function setRepairDiagnosis(diagnosis: RepairDiagnosis): void {
  repairView.diagnosis = diagnosis;
  repairView.result = null;
}

export function setRepairResult(result: RepairResult): void {
  repairView.diagnosis = null;
  repairView.result = result;
}

export function setIntegrityHistory(history: IntegrityHistory[]): void {
  repairView.history = history;
}
