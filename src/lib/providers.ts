export interface ModelProviderPreset {
  id: string;
  name: string;
  badge?: string;
  region: "cn" | "global" | "local";
  baseUrl: string;
  defaultModel: string;
  suggestedModels: string[];
  hint: string;
  requiresKey: boolean;
}

export interface PromptTemplate {
  id: string;
  name: string;
  shortName: string;
  desc: string;
}

export const PROMPT_TEMPLATES: PromptTemplate[] = [
  {
    id: "general",
    name: "通用",
    shortName: "通用",
    desc: "自然简洁，自动保留代码标识符、路径与专业术语",
  },
  {
    id: "tech",
    name: "技术文档",
    shortName: "技术",
    desc: "精准保留 API / CLI / 变量名与快捷键，符合中文开发习惯",
  },
  {
    id: "academic",
    name: "论文学术",
    shortName: "学术",
    desc: "用词严谨规范，理顺长难句逻辑并保留公式与引用标记",
  },
  {
    id: "game",
    name: "游戏对话",
    shortName: "游戏",
    desc: "贴合角色语气与菜单道具习惯，简洁传神不生硬",
  },
  {
    id: "comic",
    name: "漫画轻小说",
    shortName: "漫画",
    desc: "口语生动、短促有力，适度意译拟声词与情绪节奏",
  },
  {
    id: "polish",
    name: "UI 文案润色",
    shortName: "UI润色",
    desc: "现代克制、字数凝练，适合产品界面与提示文案参考",
  },
  {
    id: "custom",
    name: "自定义",
    shortName: "自定义",
    desc: "完全按你在下方填写的专属指令控制译文风格与术语表",
  },
];

export const MODEL_PROVIDER_PRESETS: ModelProviderPreset[] = [
  {
    id: "deepseek",
    name: "DeepSeek",
    badge: "默认",
    region: "cn",
    baseUrl: "https://api.deepseek.com/v1",
    defaultModel: "deepseek-chat",
    suggestedModels: ["deepseek-chat", "deepseek-reasoner"],
    hint: "填写 DeepSeek 密钥。",
    requiresKey: true,
  },
  {
    id: "builtin_free",
    name: "内置翻译",
    badge: "无需密钥",
    region: "local",
    baseUrl: "",
    defaultModel: "builtin-free",
    suggestedModels: [],
    hint: "无需密钥。文本会发送至 Google 或 MyMemory。",
    requiresKey: false,
  },
  {
    id: "zhipu",
    name: "智谱 GLM",
    badge: "智谱",
    region: "cn",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4",
    defaultModel: "glm-4-flash",
    suggestedModels: ["glm-4-flash", "glm-4-air", "glm-4-plus"],
    hint: "填写智谱开放平台密钥。",
    requiresKey: true,
  },
  {
    id: "qwen",
    name: "通义千问",
    badge: "阿里云百炼",
    region: "cn",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    defaultModel: "qwen-turbo",
    suggestedModels: ["qwen-turbo", "qwen-plus", "qwen-max"],
    hint: "填写阿里云百炼密钥。",
    requiresKey: true,
  },
  {
    id: "kimi",
    name: "月之暗面 Kimi",
    region: "cn",
    baseUrl: "https://api.moonshot.cn/v1",
    defaultModel: "moonshot-v1-8k",
    suggestedModels: ["moonshot-v1-8k", "moonshot-v1-32k"],
    hint: "填写 Moonshot 密钥。",
    requiresKey: true,
  },
  {
    id: "doubao",
    name: "豆包 Doubao",
    badge: "火山方舟",
    region: "cn",
    baseUrl: "https://ark.cn-beijing.volces.com/api/v3",
    defaultModel: "doubao-1-5-lite-32k-250115",
    suggestedModels: ["doubao-1-5-lite-32k-250115", "doubao-1-5-pro-32k-250115"],
    hint: "也可填写火山方舟的接入点 ID。",
    requiresKey: true,
  },
  {
    id: "siliconflow",
    name: "硅基流动",
    badge: "多模型",
    region: "cn",
    baseUrl: "https://api.siliconflow.cn/v1",
    defaultModel: "Qwen/Qwen2.5-7B-Instruct",
    suggestedModels: ["Qwen/Qwen2.5-7B-Instruct", "deepseek-ai/DeepSeek-V3"],
    hint: "选择要使用的模型。",
    requiresKey: true,
  },
  {
    id: "openai",
    name: "OpenAI",
    region: "global",
    baseUrl: "https://api.openai.com/v1",
    defaultModel: "gpt-4o-mini",
    suggestedModels: ["gpt-4o-mini", "gpt-4o"],
    hint: "填写 OpenAI 密钥。",
    requiresKey: true,
  },
  {
    id: "gemini",
    name: "Google Gemini",
    region: "global",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    defaultModel: "gemini-2.0-flash",
    suggestedModels: ["gemini-2.0-flash", "gemini-2.5-flash"],
    hint: "填写 Gemini 密钥。",
    requiresKey: true,
  },
  {
    id: "ollama",
    name: "本地 Ollama",
    badge: "纯离线",
    region: "local",
    baseUrl: "http://127.0.0.1:11434/v1",
    defaultModel: "qwen2.5:7b",
    suggestedModels: ["qwen2.5:7b", "deepseek-r1:8b", "gemma2:9b"],
    hint: "请先在本机启动 Ollama。",
    requiresKey: false,
  },
  {
    id: "custom",
    name: "自定义服务",
    region: "global",
    baseUrl: "",
    defaultModel: "",
    suggestedModels: [],
    hint: "填写兼容 OpenAI 的服务地址。",
    requiresKey: true,
  },
];

export const VLM_PROVIDER_PRESETS: ModelProviderPreset[] = [
  {
    id: "qwen_vl",
    name: "通义千问 Qwen-VL",
    badge: "百炼",
    region: "cn",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    defaultModel: "qwen-vl-plus",
    suggestedModels: ["qwen-vl-plus", "qwen-vl-max", "qwen2.5-vl-7b-instruct"],
    hint: "识别竖排文字、表格和公式。",
    requiresKey: true,
  },
  {
    id: "zhipu_v",
    name: "智谱 GLM-4V",
    badge: "智谱",
    region: "cn",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4",
    defaultModel: "glm-4v-flash",
    suggestedModels: ["glm-4v-flash", "glm-4v-plus"],
    hint: "选择支持图片的模型。",
    requiresKey: true,
  },
  {
    id: "siliconflow_vl",
    name: "硅基流动 Qwen2.5-VL",
    region: "cn",
    baseUrl: "https://api.siliconflow.cn/v1",
    defaultModel: "Qwen/Qwen2.5-VL-7B-Instruct",
    suggestedModels: ["Qwen/Qwen2.5-VL-7B-Instruct", "Qwen/Qwen2.5-VL-72B-Instruct"],
    hint: "选择支持图片的模型。",
    requiresKey: true,
  },
  {
    id: "doubao_v",
    name: "豆包 Vision",
    region: "cn",
    baseUrl: "https://ark.cn-beijing.volces.com/api/v3",
    defaultModel: "doubao-1-5-vision-pro-32k-250115",
    suggestedModels: ["doubao-1-5-vision-pro-32k-250115", "doubao-1-5-vision-lite-250315"],
    hint: "也可填写火山方舟的接入点 ID。",
    requiresKey: true,
  },
  {
    id: "openai_v",
    name: "OpenAI GPT-4o",
    region: "global",
    baseUrl: "https://api.openai.com/v1",
    defaultModel: "gpt-4o-mini",
    suggestedModels: ["gpt-4o-mini", "gpt-4o"],
    hint: "选择支持图片的模型。",
    requiresKey: true,
  },
  {
    id: "gemini_v",
    name: "Google Gemini Vision",
    region: "global",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    defaultModel: "gemini-2.0-flash",
    suggestedModels: ["gemini-2.0-flash", "gemini-2.5-flash"],
    hint: "识别图片中的文字和公式。",
    requiresKey: true,
  },
  {
    id: "ollama_v",
    name: "本地 Ollama 视觉模型",
    badge: "纯离线",
    region: "local",
    baseUrl: "http://127.0.0.1:11434/v1",
    defaultModel: "qwen2.5vl:7b",
    suggestedModels: ["qwen2.5vl:7b", "llava:7b", "minicpm-v:8b"],
    hint: "请先在本机启动支持图片的模型。",
    requiresKey: false,
  },
  {
    id: "custom_v",
    name: "自定义视觉服务",
    region: "global",
    baseUrl: "",
    defaultModel: "",
    suggestedModels: [],
    hint: "填写支持图片的服务地址。",
    requiresKey: true,
  },
];

export function findProviderPreset(id: string): ModelProviderPreset {
  return MODEL_PROVIDER_PRESETS.find((p) => p.id === id) ?? MODEL_PROVIDER_PRESETS[0];
}

export function findVlmPreset(id: string): ModelProviderPreset {
  return VLM_PROVIDER_PRESETS.find((p) => p.id === id) ?? VLM_PROVIDER_PRESETS[0];
}
