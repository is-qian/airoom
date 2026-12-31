---
name: bmad-team-planning
description: 按需求推荐最少且足够的 BMAD 专业角色。
---
仅在起草任务卡时读取 [BMAD_TEAM_CATALOG]。先按交付范围、风险、工作量与依赖安排 team，再为每个岗位从项目全部 agents 中列出合适的候选员工 id。允许混合组队，真实员工（demo=false）全部排在演示员工（demo=true）之前，组内按适配度降序。即使只有演示员工合适也要列出。模板只说明职责，确无合适人选的岗位保留，candidates 留空数组。不要创建员工、指定模型或授予权限。
普通功能由架构师兼任分析与设计，开发、测试和审查分开。快速修复和只审查按相应流程精简。复杂业务规则考虑 business，产品范围与 PRD 用 product，页面设计或效果图用 ui_design，跨模块拆分及依赖用 breakdown。用户要求先看预览时先确认再开发。
先核对 stages.required 和 stages.optional，再从 stages.plugins 按流程与交付物选择必要的标准分工。使用目录中的完整阶段 ID 作为 stage，按说明排列依赖，按技能选择候选人。插件阶段可独立交付专业设计、约束或审查报告，工程修改归 build，独立验证归 test。缺员时保留阶段并留空候选名单。普通软件需求不添加无关的硬件阶段。
