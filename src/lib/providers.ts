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
    name: "通用精准",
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
    name: "自定义 Prompt",
    shortName: "自定义",
    desc: "完全按你在下方填写的专属指令控制译文风格与术语表",
  },
];

export const MODEL_PROVIDER_PRESETS: ModelProviderPreset[] = [
  {
    id: "deepseek",
    name: "DeepSeek",
    badge: "默认 · 极速",
    region: "cn",
    baseUrl: "https://api.deepseek.com/v1",
    defaultModel: "deepseek-chat",
    suggestedModels: ["deepseek-chat", "deepseek-reasoner"],
    hint: "国内直连极快、中英互译质量极佳；未填 Key 时会自动降级为内置免 Key 翻译",
    requiresKey: true,
  },
  {
    id: "builtin_free",
    name: "内置免 Key 翻译",
    badge: "零配置可用",
    region: "local",
    baseUrl: "",
    defaultModel: "builtin-free",
    suggestedModels: [],
    hint: "无需 API Key 开箱即用（Google / MyMemory 自动双通道兜底），适合零配置日常速查",
    requiresKey: false,
  },
  {
    id: "zhipu",
    name: "智谱 GLM",
    badge: "免费/极速",
    region: "cn",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4",
    defaultModel: "glm-4-flash",
    suggestedModels: ["glm-4-flash", "glm-4-air", "glm-4-plus"],
    hint: "BigModel 开放平台，glm-4-flash 响应快且适合高频截图翻译",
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
    hint: "阿里云百炼 OpenAI 兼容接口，qwen-turbo 延迟极低",
    requiresKey: true,
  },
  {
    id: "kimi",
    name: "月之暗面 Kimi",
    region: "cn",
    baseUrl: "https://api.moonshot.cn/v1",
    defaultModel: "moonshot-v1-8k",
    suggestedModels: ["moonshot-v1-8k", "moonshot-v1-32k"],
    hint: "Moonshot 开放平台，长文档与技术语境自然",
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
    hint: "火山方舟接口，也可直接填写你创建的推理接入点 ID（ep-...）",
    requiresKey: true,
  },
  {
    id: "siliconflow",
    name: "硅基流动",
    badge: "聚合加速",
    region: "cn",
    baseUrl: "https://api.siliconflow.cn/v1",
    defaultModel: "Qwen/Qwen2.5-7B-Instruct",
    suggestedModels: ["Qwen/Qwen2.5-7B-Instruct", "deepseek-ai/DeepSeek-V3"],
    hint: "国内高速聚合平台，支持多款开源模型一键切换",
    requiresKey: true,
  },
  {
    id: "openai",
    name: "OpenAI",
    region: "global",
    baseUrl: "https://api.openai.com/v1",
    defaultModel: "gpt-4o-mini",
    suggestedModels: ["gpt-4o-mini", "gpt-4o"],
    hint: "海外接口，国内环境建议配置下方代理或中转 Base URL",
    requiresKey: true,
  },
  {
    id: "gemini",
    name: "Google Gemini",
    region: "global",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    defaultModel: "gemini-2.0-flash",
    suggestedModels: ["gemini-2.0-flash", "gemini-2.5-flash"],
    hint: "Gemini OpenAI 兼容端点，flash 系列速度快",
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
    hint: "本机运行 Ollama 服务，无需 API Key 即可全离线翻译",
    requiresKey: false,
  },
  {
    id: "custom",
    name: "自定义端点",
    region: "global",
    baseUrl: "",
    defaultModel: "",
    suggestedModels: [],
    hint: "兼容任意 OpenAI Chat Completions (/v1/chat/completions) 中转或私有部署",
    requiresKey: true,
  },
];

export const VLM_PROVIDER_PRESETS: ModelProviderPreset[] = [
  {
    id: "qwen_vl",
    name: "通义千问 Qwen-VL",
    badge: "国内推荐",
    region: "cn",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    defaultModel: "qwen-vl-plus",
    suggestedModels: ["qwen-vl-plus", "qwen-vl-max", "qwen2.5-vl-7b-instruct"],
    hint: "对中文艺术字、竖排漫画、复杂表格与公式识别能力极强，国内直连速度快",
    requiresKey: true,
  },
  {
    id: "zhipu_v",
    name: "智谱 GLM-4V",
    badge: "免费/极速",
    region: "cn",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4",
    defaultModel: "glm-4v-flash",
    suggestedModels: ["glm-4v-flash", "glm-4v-plus"],
    hint: "glm-4v-flash 免费高速，适合作为日常 VLM 兜底引擎",
    requiresKey: true,
  },
  {
    id: "siliconflow_vl",
    name: "硅基流动 Qwen2.5-VL",
    region: "cn",
    baseUrl: "https://api.siliconflow.cn/v1",
    defaultModel: "Qwen/Qwen2.5-VL-7B-Instruct",
    suggestedModels: ["Qwen/Qwen2.5-VL-7B-Instruct", "Qwen/Qwen2.5-VL-72B-Instruct"],
    hint: "国内聚合高速端点，支持开源多模态模型",
    requiresKey: true,
  },
  {
    id: "doubao_v",
    name: "豆包 Vision",
    region: "cn",
    baseUrl: "https://ark.cn-beijing.volces.com/api/v3",
    defaultModel: "doubao-1-5-vision-pro-32k-250115",
    suggestedModels: ["doubao-1-5-vision-pro-32k-250115", "doubao-1-5-vision-lite-250315"],
    hint: "火山方舟视觉大模型，也支持填写自定义推理接入点 ID",
    requiresKey: true,
  },
  {
    id: "openai_v",
    name: "OpenAI GPT-4o",
    region: "global",
    baseUrl: "https://api.openai.com/v1",
    defaultModel: "gpt-4o-mini",
    suggestedModels: ["gpt-4o-mini", "gpt-4o"],
    hint: "多模态综合理解顶尖，国内环境建议配合代理使用",
    requiresKey: true,
  },
  {
    id: "gemini_v",
    name: "Google Gemini Vision",
    region: "global",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    defaultModel: "gemini-2.0-flash",
    suggestedModels: ["gemini-2.0-flash", "gemini-2.5-flash"],
    hint: "原生多模态视觉理解极强，擅长文档排版与公式识别",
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
    hint: "全离线运行本地多模态模型，图片绝不离开本机",
    requiresKey: false,
  },
  {
    id: "custom_v",
    name: "自定义 VLM 端点",
    region: "global",
    baseUrl: "",
    defaultModel: "",
    suggestedModels: [],
    hint: "兼容任意支持 image_url 的 OpenAI Chat Completions 视觉接口",
    requiresKey: true,
  },
];

export function findProviderPreset(id: string): ModelProviderPreset {
  return MODEL_PROVIDER_PRESETS.find((p) => p.id === id) ?? MODEL_PROVIDER_PRESETS[0];
}

export function findVlmPreset(id: string): ModelProviderPreset {
  return VLM_PROVIDER_PRESETS.find((p) => p.id === id) ?? VLM_PROVIDER_PRESETS[0];
}
