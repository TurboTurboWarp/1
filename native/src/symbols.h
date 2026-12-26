#pragma once
#include <string>
#include <unordered_map>
/// 生成した機械語から参照できるもの
const std::unordered_map<std::string, void *> &symbols();
/// 作品の wasm が輸入するもののうち、JS では Math.* を渡しているもの
bool is_math(const char *name);
