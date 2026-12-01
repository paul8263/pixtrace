export interface TagColorOption {
  value: string;
  label: string;
}

export const TAG_COLORS: TagColorOption[] = [
  { value: "red", label: "红" },
  { value: "orange", label: "橙" },
  { value: "amber", label: "琥珀" },
  { value: "green", label: "绿" },
  { value: "teal", label: "青" },
  { value: "blue", label: "蓝" },
  { value: "violet", label: "紫" },
  { value: "pink", label: "粉" },
  { value: "gray", label: "灰" },
];

export const DEFAULT_TAG_COLOR = "blue";
