import type { ModalProps } from '@heroui/react';

export const FAST_MODAL_CLASSNAMES = {
  backdrop: 'modal-backdrop-fast',
  base: 'modal-panel-fast',
} as const;

export function getFastModalClassNames(
  extra?: ModalProps['classNames'],
): ModalProps['classNames'] {
  return {
    ...extra,
    backdrop: extra?.backdrop
      ? `${FAST_MODAL_CLASSNAMES.backdrop} ${extra.backdrop}`
      : FAST_MODAL_CLASSNAMES.backdrop,
    base: extra?.base
      ? `${FAST_MODAL_CLASSNAMES.base} ${extra.base}`
      : FAST_MODAL_CLASSNAMES.base,
  };
}

export const FAST_MODAL_PROPS = {
  disableAnimation: true,
  backdrop: 'opaque',
  classNames: FAST_MODAL_CLASSNAMES,
} satisfies Pick<ModalProps, 'disableAnimation' | 'backdrop' | 'classNames'>;
