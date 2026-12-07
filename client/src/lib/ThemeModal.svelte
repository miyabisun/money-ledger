<script lang="ts">
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import { loadTheme, saveTheme, type ThemeChoice } from "./theme";

  let { onclose }: { onclose: () => void } = $props();

  let choice = $state<ThemeChoice>(loadTheme());

  const options: { value: ThemeChoice; label: string; icon: string }[] = [
    { value: "system", label: "自動", icon: "monitor" },
    { value: "light", label: "ライト", icon: "sun" },
    { value: "dark", label: "ダーク", icon: "moon" },
  ];

  let radioButtons = $state<(HTMLButtonElement | undefined)[]>([]);

  // Keep the modal open after selection so the theme change is visible immediately
  // (DESIGN.md, Menu and theme settings).
  function choose(value: ThemeChoice) {
    choice = value;
    saveTheme(value);
  }

  function onkeydown(event: KeyboardEvent, index: number) {
    let nextIndex: number | undefined;
    if (event.key === "ArrowDown" || event.key === "ArrowRight") {
      nextIndex = (index + 1) % options.length;
    } else if (event.key === "ArrowUp" || event.key === "ArrowLeft") {
      nextIndex = (index - 1 + options.length) % options.length;
    } else if (event.key === "Home") {
      nextIndex = 0;
    } else if (event.key === "End") {
      nextIndex = options.length - 1;
    }
    if (nextIndex === undefined) {
      return;
    }
    event.preventDefault();
    choose(options[nextIndex].value);
    radioButtons[nextIndex]?.focus();
  }
</script>

<Modal title="テーマ設定" {onclose}>
  <div class="options" role="radiogroup" aria-label="テーマ">
    {#each options as option, index (option.value)}
      <button
        class="option"
        class:selected={choice === option.value}
        type="button"
        role="radio"
        aria-checked={choice === option.value}
        tabindex={choice === option.value ? 0 : -1}
        data-autofocus={choice === option.value ? "" : undefined}
        bind:this={radioButtons[index]}
        onclick={() => choose(option.value)}
        onkeydown={(event) => onkeydown(event, index)}
      >
        <Icon name={option.icon} />
        <span>{option.label}</span>
      </button>
    {/each}
  </div>
</Modal>

<style lang="sass">
  .options
    display: flex
    flex-direction: column
    gap: var(--sp-2)

  .option
    display: flex
    align-items: center
    gap: var(--sp-2)
    min-height: 44px
    padding: var(--sp-2) var(--sp-3)
    border: 1px solid var(--c-border)
    border-radius: var(--radius-sm)
    background: var(--c-surface-raised)
    color: var(--c-on-surface)
    font-size: var(--fs-md)
    font-weight: 500
    cursor: pointer

    &:hover
      background: var(--c-hover-1)

    &.selected
      border-color: var(--c-accent)
      background: var(--c-accent-subtle)
</style>
