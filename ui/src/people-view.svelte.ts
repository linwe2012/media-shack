export interface FaceGroup {
  id: string;
  label: string | null;
  is_unassigned: boolean;
  is_excluded: boolean;
  sample_crop_path: string | null;
  observation_count: number;
  media_count: number;
}

export interface FaceObservation {
  id: string;
  file_key: string;
  path: string;
  group_id: string | null;
  timestamp_secs: number;
  bbox_json: string;
  crop_path: string | null;
  confidence: number;
  is_excluded: boolean;
}

export const peopleView = $state({
  groups: [] as FaceGroup[],
  observations: [] as FaceObservation[],
  selectedGroupId: null as string | null,
});

export function updatePeopleView(groups: FaceGroup[], selectedGroupId: string | null, observations: FaceObservation[]): void {
  peopleView.groups = groups;
  peopleView.selectedGroupId = selectedGroupId;
  peopleView.observations = observations;
}
