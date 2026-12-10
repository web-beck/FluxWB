import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, type Settings } from "../lib/api";

export function useSettings() {
  return useQuery({ queryKey: ["settings"], queryFn: api.getSettings });
}

export function useSaveSettings() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (s: Settings) => api.saveSettings(s),
    onSuccess: (saved) => qc.setQueryData(["settings"], saved),
  });
}
