import { Accordion, AccordionItem, Button, Checkbox, Input, Textarea } from '@heroui/react';
import { MessageSquare, Plus, Trash2 } from 'lucide-react';
import { useTranslation } from 'react-i18next';

import { Gateway } from '../../../types/gateway';

interface PromptArgument {
  name: string;
  description: string;
  required: boolean;
}

interface PromptsConfigProps {
  parsedConfig: Gateway;
  updateConfig: (newData: Partial<Gateway>) => void;
}

export function PromptsConfig({ parsedConfig, updateConfig }: PromptsConfigProps) {
  const { t } = useTranslation();
  const prompts = parsedConfig?.prompts || [];

  const updatePrompt = (index: number, field: string, value: unknown) => {
    const updatedPrompts = [...prompts];
    updatedPrompts[index] = {
      ...updatedPrompts[index],
      [field]: value,
    };
    updateConfig({ prompts: updatedPrompts });
  };

  const updateArgument = (
    promptIndex: number,
    argIndex: number,
    field: keyof PromptArgument,
    value: string | boolean,
  ) => {
    const updatedPrompts = [...prompts];
    const updatedArgs = [...(updatedPrompts[promptIndex]?.arguments || [])];
    updatedArgs[argIndex] = { ...updatedArgs[argIndex], [field]: value };
    updatedPrompts[promptIndex] = {
      ...updatedPrompts[promptIndex],
      arguments: updatedArgs,
    };
    updateConfig({ prompts: updatedPrompts });
  };

  const addArgument = (promptIndex: number) => {
    const updatedPrompts = [...prompts];
    const updatedArgs = [...(updatedPrompts[promptIndex]?.arguments || [])];
    updatedArgs.push({ name: '', description: '', required: false });
    updatedPrompts[promptIndex] = {
      ...updatedPrompts[promptIndex],
      arguments: updatedArgs,
    };
    updateConfig({ prompts: updatedPrompts });
  };

  const removeArgument = (promptIndex: number, argIndex: number) => {
    const updatedPrompts = [...prompts];
    const updatedArgs = [...(updatedPrompts[promptIndex]?.arguments || [])];
    updatedArgs.splice(argIndex, 1);
    updatedPrompts[promptIndex] = {
      ...updatedPrompts[promptIndex],
      arguments: updatedArgs,
    };
    updateConfig({ prompts: updatedPrompts });
  };

  const addPrompt = () => {
    const updatedPrompts = [...prompts, { name: '', description: '', arguments: [] }];
    updateConfig({ prompts: updatedPrompts });
  };

  const removePrompt = (index: number) => {
    const updatedPrompts = [...prompts];
    updatedPrompts.splice(index, 1);
    updateConfig({ prompts: updatedPrompts });
  };

  return (
    <div className="space-y-4">
      <Accordion variant="splitted">
        {prompts.map((prompt, promptIdx) => (
          <AccordionItem
            key={promptIdx}
            title={prompt.name || t('gateway.prompt') || 'Prompt'}
            subtitle={prompt.description}
            classNames={{ base: 'rounded-2xl border border-black/[0.05] shadow-none bg-white dark:bg-zinc-900' }}
            startContent={<MessageSquare className="w-4 h-4 text-default-500" />}
          >
            <div className="p-1 flex flex-col gap-4">
              <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                <Input
                  size="sm"
                  variant="bordered"
                  labelPlacement="outside"
                  label={t('gateway.prompt_name') || 'Prompt Name'}
                  placeholder={t('gateway.prompt_name_placeholder', '例如 summarize')}
                  value={prompt.name}
                  onValueChange={(val) => updatePrompt(promptIdx, 'name', val)}
                />
                <Input
                  size="sm"
                  variant="bordered"
                  labelPlacement="outside"
                  label={t('gateway.description') || 'Description'}
                  placeholder={t('gateway.description_placeholder', '提示词用途简述')}
                  value={prompt.description}
                  onValueChange={(val) => updatePrompt(promptIdx, 'description', val)}
                />
              </div>

              <div className="bg-default-50 dark:bg-zinc-900/60 p-4 rounded-xl border border-divider flex flex-col gap-3">
                <div className="flex justify-between items-center gap-2">
                  <h4 className="text-sm font-semibold">{t('gateway.arguments') || 'Arguments'}</h4>
                  <Button
                    size="sm"
                    variant="bordered"
                    className="bg-content1 dark:bg-content2 border-divider text-default-700 dark:text-zinc-200"
                    startContent={<Plus className="w-3.5 h-3.5" />}
                    onPress={() => addArgument(promptIdx)}
                  >
                    {t('gateway.add_argument') || 'Add Argument'}
                  </Button>
                </div>

                {prompt.arguments &&
                  prompt.arguments.map((arg, argIdx) => (
                    <div
                      key={argIdx}
                      className="grid grid-cols-1 md:grid-cols-4 gap-3 items-end rounded-medium border border-divider bg-content1 p-3"
                    >
                      <Input
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        label={t('gateway.argument_name') || 'Name'}
                        placeholder={t('gateway.argument_name_placeholder', '参数名')}
                        value={arg.name}
                        onValueChange={(val) => updateArgument(promptIdx, argIdx, 'name', val)}
                      />
                      <Input
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        label={t('gateway.argument_description') || 'Description'}
                        placeholder={t('gateway.argument_description_placeholder', '参数说明')}
                        value={arg.description}
                        onValueChange={(val) =>
                          updateArgument(promptIdx, argIdx, 'description', val)
                        }
                      />
                      <div className="pb-1">
                        <Checkbox
                          size="sm"
                          isSelected={arg.required}
                          onValueChange={(checked) =>
                            updateArgument(promptIdx, argIdx, 'required', checked)
                          }
                        >
                          <span className="text-sm">{t('gateway.required') || 'Required'}</span>
                        </Checkbox>
                      </div>
                      <Button
                        variant="light"
                        size="sm"
                        className="text-default-500 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                        startContent={<Trash2 className="w-3.5 h-3.5" />}
                        onPress={() => removeArgument(promptIdx, argIdx)}
                      >
                        {t('gateway.remove_argument') || 'Remove'}
                      </Button>
                    </div>
                  ))}
              </div>

              <div className="bg-default-50 dark:bg-zinc-900/60 p-4 rounded-xl border border-divider flex flex-col gap-3">
                <div className="flex justify-between items-center gap-2">
                  <h4 className="text-sm font-semibold">
                    {t('gateway.prompt_response') || 'Prompt Response'}
                  </h4>
                  <Button
                    size="sm"
                    variant="bordered"
                    className="bg-content1 dark:bg-content2 border-divider text-default-700 dark:text-zinc-200"
                    startContent={<Plus className="w-3.5 h-3.5" />}
                    onPress={() => {
                      const updatedPrompts = [...prompts];
                      const promptResponse = updatedPrompts[promptIdx].promptResponse || [];
                      promptResponse.push({ role: '', content: { type: 'text', text: '' } });
                      updatedPrompts[promptIdx] = {
                        ...updatedPrompts[promptIdx],
                        promptResponse,
                      };
                      updateConfig({ prompts: updatedPrompts });
                    }}
                  >
                    {t('gateway.add_prompt_response') || 'Add Response'}
                  </Button>
                </div>

                {prompt.promptResponse &&
                  prompt.promptResponse.map((ret, retIdx) => (
                    <div
                      key={retIdx}
                      className="grid grid-cols-1 md:grid-cols-5 gap-3 items-end rounded-medium border border-divider bg-content1 p-3"
                    >
                      <Input
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        label={t('gateway.prompt_response_role') || 'Role'}
                        placeholder="user / assistant"
                        value={ret.role}
                        onValueChange={(val) => {
                          const updatedPrompts = [...prompts];
                          const promptResponse = [
                            ...(updatedPrompts[promptIdx].promptResponse || []),
                          ];
                          promptResponse[retIdx] = { ...promptResponse[retIdx], role: val };
                          updatedPrompts[promptIdx] = {
                            ...updatedPrompts[promptIdx],
                            promptResponse,
                          };
                          updateConfig({ prompts: updatedPrompts });
                        }}
                      />
                      <Input
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        label={t('gateway.prompt_response_type') || 'Content Type'}
                        placeholder="text"
                        value={ret.content.type}
                        onValueChange={(val) => {
                          const updatedPrompts = [...prompts];
                          const promptResponse = [
                            ...(updatedPrompts[promptIdx].promptResponse || []),
                          ];
                          promptResponse[retIdx] = {
                            ...promptResponse[retIdx],
                            content: { ...promptResponse[retIdx].content, type: val },
                          };
                          updatedPrompts[promptIdx] = {
                            ...updatedPrompts[promptIdx],
                            promptResponse,
                          };
                          updateConfig({ prompts: updatedPrompts });
                        }}
                      />
                      <Textarea
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        label={t('gateway.prompt_response_text') || 'Text'}
                        value={ret.content.text}
                        minRows={3}
                        maxRows={8}
                        className="md:col-span-2"
                        onValueChange={(val) => {
                          const updatedPrompts = [...prompts];
                          const promptResponse = [
                            ...(updatedPrompts[promptIdx].promptResponse || []),
                          ];
                          promptResponse[retIdx] = {
                            ...promptResponse[retIdx],
                            content: { ...promptResponse[retIdx].content, text: val },
                          };
                          updatedPrompts[promptIdx] = {
                            ...updatedPrompts[promptIdx],
                            promptResponse,
                          };
                          updateConfig({ prompts: updatedPrompts });
                        }}
                      />
                      <Button
                        variant="light"
                        size="sm"
                        className="text-default-500 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                        startContent={<Trash2 className="w-3.5 h-3.5" />}
                        onPress={() => {
                          const updatedPrompts = [...prompts];
                          const promptResponse = [
                            ...(updatedPrompts[promptIdx].promptResponse || []),
                          ];
                          promptResponse.splice(retIdx, 1);
                          updatedPrompts[promptIdx] = {
                            ...updatedPrompts[promptIdx],
                            promptResponse,
                          };
                          updateConfig({ prompts: updatedPrompts });
                        }}
                      >
                        {t('gateway.remove_prompt_response') || 'Remove'}
                      </Button>
                    </div>
                  ))}
              </div>

              <div className="flex justify-end">
                <Button
                  variant="light"
                  size="sm"
                  className="text-default-500 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                  startContent={<Trash2 className="w-3.5 h-3.5" />}
                  onPress={() => removePrompt(promptIdx)}
                >
                  {t('gateway.remove_prompt') || 'Remove Prompt'}
                </Button>
              </div>
            </div>
          </AccordionItem>
        ))}
      </Accordion>

      <div className="flex justify-center">
        <Button
          color="primary"
          radius="full"
          className="h-9 px-4 font-medium shadow-sm shadow-black/10"
          startContent={<Plus className="w-4 h-4" />}
          onPress={addPrompt}
        >
          {t('gateway.add_prompt') || 'Add Prompt'}
        </Button>
      </div>
    </div>
  );
}
