import { flushPromises, type VueWrapper } from "@vue/test-utils";

type NodeWrapper = {
  element: Element;
  attributes: (key: string) => string | undefined;
  trigger: (event: string) => Promise<void> | void;
  setValue: (value: string) => Promise<void> | void;
  findAll: (selector: string) => NodeWrapper[];
  text: () => string;
};

/**
 * Drive a `SelectMenu` (or leftover native `<select>`) from tests the way
 * `setValue` used to work on native selects.
 */
export async function setSelect(
  wrapper: VueWrapper<unknown>,
  id: string,
  value: string,
): Promise<void> {
  const trigger = wrapper.get(`#${CSS.escape(id)}`) as unknown as NodeWrapper;
  if (trigger.element instanceof HTMLSelectElement) {
    await trigger.setValue(value);
    return;
  }
  if (trigger.attributes("aria-expanded") !== "true") {
    await trigger.trigger("click");
  }
  const option = findOption(wrapper, trigger, value);
  if (option === undefined) {
    throw new Error(`SelectMenu #${id}: no option with value ${JSON.stringify(value)}`);
  }
  await option.trigger("click");
}

/** Current value of a SelectMenu trigger (or native select). */
export function selectValue(wrapper: VueWrapper<unknown>, id: string): string {
  const trigger = wrapper.get(`#${CSS.escape(id)}`) as unknown as NodeWrapper;
  if (trigger.element instanceof HTMLSelectElement) {
    return trigger.element.value;
  }
  return trigger.attributes("data-value") ?? "";
}

/** Labels currently offered by the select (opens the menu when needed). */
export async function selectOptionLabels(
  wrapper: VueWrapper<unknown>,
  id: string,
): Promise<string[]> {
  const options = await openOptions(wrapper, id);
  return options.map((option) => option.text().replace("✓", "").trim());
}

/** Option values currently offered by the select (opens the menu when needed). */
export async function selectOptionValues(
  wrapper: VueWrapper<unknown>,
  id: string,
): Promise<string[]> {
  const options = await openOptions(wrapper, id);
  return options.map((option) => option.attributes("data-value") ?? "");
}

async function openOptions(wrapper: VueWrapper<unknown>, id: string): Promise<NodeWrapper[]> {
  const trigger = wrapper.get(`#${CSS.escape(id)}`) as unknown as NodeWrapper;
  if (trigger.element instanceof HTMLSelectElement) {
    return trigger.findAll("option");
  }
  if (trigger.attributes("aria-expanded") !== "true") {
    await trigger.trigger("click");
  }
  return optionsFor(wrapper, trigger);
}

function findOption(
  wrapper: VueWrapper<unknown>,
  trigger: NodeWrapper,
  value: string,
): NodeWrapper | undefined {
  return optionsFor(wrapper, trigger).find((option) => option.attributes("data-value") === value);
}

function optionsFor(wrapper: VueWrapper<unknown>, trigger: NodeWrapper): NodeWrapper[] {
  const listId = trigger.attributes("aria-controls");
  if (listId) {
    const scoped = wrapper.findAll(`#${CSS.escape(listId)} [role="option"]`) as unknown as NodeWrapper[];
    if (scoped.length > 0) {
      return scoped;
    }
  }
  return wrapper.findAll('[role="option"]') as unknown as NodeWrapper[];
}

/** Raw-DOM variant for tests that query `document.body` instead of a wrapper. */
export async function setSelectInElement(
  root: ParentNode,
  id: string,
  value: string,
): Promise<void> {
  const trigger = root.querySelector<HTMLElement>(`#${CSS.escape(id)}`);
  if (trigger === null) {
    throw new Error(`missing #${id}`);
  }
  if (trigger instanceof HTMLSelectElement) {
    trigger.value = value;
    trigger.dispatchEvent(new Event("change", { bubbles: true }));
    return;
  }
  if (trigger.getAttribute("aria-expanded") !== "true") {
    trigger.click();
    await flushPromises();
  }
  const listId = trigger.getAttribute("aria-controls");
  const scope: ParentNode = listId
    ? (root.querySelector(`#${CSS.escape(listId)}`) ?? root)
    : root;
  const option = [...scope.querySelectorAll<HTMLElement>('[role="option"]')].find(
    (node) => node.dataset["value"] === value,
  );
  if (option === undefined) {
    throw new Error(`SelectMenu #${id}: no option with value ${JSON.stringify(value)}`);
  }
  option.click();
}

export function selectValueInElement(root: ParentNode, id: string): string | null {
  const trigger = root.querySelector<HTMLElement>(`#${CSS.escape(id)}`);
  if (trigger === null) {
    return null;
  }
  if (trigger instanceof HTMLSelectElement) {
    return trigger.value;
  }
  return trigger.getAttribute("data-value");
}

export async function selectOptionLabelsInElement(
  root: ParentNode,
  id: string,
): Promise<string[]> {
  const trigger = root.querySelector<HTMLElement>(`#${CSS.escape(id)}`);
  if (trigger === null) {
    return [];
  }
  if (trigger instanceof HTMLSelectElement) {
    return [...trigger.options].map((option) => option.textContent?.trim() ?? "");
  }
  if (trigger.getAttribute("aria-expanded") !== "true") {
    trigger.click();
    await flushPromises();
  }
  const listId = trigger.getAttribute("aria-controls");
  const scope: ParentNode = listId
    ? (root.querySelector(`#${CSS.escape(listId)}`) ?? root)
    : root;
  return [...scope.querySelectorAll('[role="option"]')].map(
    (option) => option.textContent?.replace("✓", "").trim() ?? "",
  );
}
